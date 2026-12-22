use std::sync::Mutex;
use std::sync::atomic::{
    AtomicU64,
    Ordering::{Acquire, Relaxed, Release, SeqCst},
};
use std::time::Duration;

use super::{
    ACTION_IN_FLIGHT, Deciding, ENABLED, INPUT_WAIT_NS, PERIOD, PERIOD_CLOSED,
    PERIOD_LONGEST_STALL_US, PERIOD_ROTATION, PERIOD_STARTED_NS, PERIOD_WRITERS, in_period, now_ns,
    on_main,
};
use crate::freeze::cause::WaitKind;
use crate::freeze::load::Load;
use crate::freeze::{self, Stack};
use crate::trace;

pub const STALL_FLOOR_US: u64 = 250_000;
pub(crate) const MAX_HANGS: usize = 8;
pub const MAX_HANG_EVENTS: usize = 5;
pub const STALL_LIMITS_US: [u64; 5] = [500_000, 1_000_000, 2_000_000, 5_000_000, 10_000_000];
pub const STALL_NAMES: [&str; 6] = ["250_500ms", "500ms_1s", "1_2s", "2_5s", "5_10s", "over_10s"];

pub(crate) static STALLS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
pub(crate) static LONGEST_STALL_US: AtomicU64 = AtomicU64::new(0);
pub(crate) static LONGEST_PAUSE_US: AtomicU64 = AtomicU64::new(0);
pub(crate) static BUSY_SINCE_NS: AtomicU64 = AtomicU64::new(0);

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
    pub late_stack: Stack,
    pub wait: Option<WaitKind>,
    pub leaf_samples: Option<u8>,
    pub load: Load,
    pub ongoing: bool,
    pub last_activity: &'static str,
    pub unmeasured_ms: u64,
    pub last_action: &'static str,
    pub last_action_ago_ms: Option<u64>,
    pub input_ago_ms: Option<u64>,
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
            late_stack: Stack::EMPTY,
            wait: None,
            leaf_samples: None,
            load: Load::default(),
            ongoing: false,
            last_activity: "none",
            unmeasured_ms: 0,
            last_action: "none",
            last_action_ago_ms: None,
            input_ago_ms: None,
        }
    }
}

struct Hangs {
    recent: [Option<Hang>; MAX_HANGS],
    next: usize,
    total: u64,
    queued: Vec<Hang>,
    queued_ever: usize,
    still_busy: StillBusyEvents,
    stuck: Option<Hang>,
}

static HANGS: Mutex<Hangs> = Mutex::new(Hangs {
    recent: [None; MAX_HANGS],
    next: 0,
    total: 0,
    queued: Vec::new(),
    queued_ever: 0,
    still_busy: StillBusyEvents::EMPTY,
    stuck: None,
});

pub const HANG_EVENT_FLOOR_US: u64 = 400_000;

pub(super) static REPORTED_UNTIL_NS: AtomicU64 = AtomicU64::new(0);

#[cold]
pub(super) fn blocked_main(
    start_ns: u64,
    end_ns: u64,
    us: u64,
    name: &'static str,
    period: Option<u64>,
) {
    LONGEST_PAUSE_US.fetch_max(us, Relaxed);
    if start_ns < REPORTED_UNTIL_NS.load(Relaxed) {
        return;
    }
    REPORTED_UNTIL_NS.fetch_max(end_ns, Relaxed);
    stall(start_ns, us, name, period);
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
    LONGEST_PAUSE_US.fetch_max(us, Relaxed);
    let eventful = us >= HANG_EVENT_FLOOR_US;
    let action_in_flight = if eventful { action_in_flight() } else { "none" };
    let captured = eventful.then(|| freeze::take(at_ns));
    let mut hang = Hang {
        at_ns,
        us,
        culprit,
        input_wait_us: INPUT_WAIT_NS.load(Relaxed) / 1_000,
        action_in_flight,
        app_active: captured.as_ref().and_then(|taken| taken.app_active),
        samples: captured.as_ref().and_then(|taken| taken.samples),
        stack: captured.as_ref().map_or(Stack::EMPTY, |taken| taken.stack),
        late_stack: captured
            .as_ref()
            .map_or(Stack::EMPTY, |taken| taken.late_stack),
        wait: captured.as_ref().and_then(|taken| taken.wait),
        leaf_samples: captured.as_ref().and_then(|taken| taken.leaf_samples),
        load: captured.map_or_else(Load::default, |taken| taken.load),
        ..Hang::default()
    };
    if eventful {
        attribute(&mut hang);
    }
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
    hangs.stuck = None;
    let slot = hangs.next;
    hangs.recent[slot] = Some(hang);
    hangs.next = (slot + 1) % MAX_HANGS;
    hangs.total += 1;
    if counted && eventful && hangs.queued_ever < MAX_HANG_EVENTS {
        hangs.queued_ever += 1;
        hangs.queued.push(hang);
    }
    drop(hangs);
    drop(deciding);
    crate::wake_reporter();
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
    super::forget_attribution();
    if let Ok(mut hangs) = HANGS.lock() {
        hangs.queued.clear();
        hangs.queued_ever = 0;
        hangs.still_busy = StillBusyEvents::EMPTY;
        hangs.stuck = None;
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

pub(crate) fn stuck() -> Option<Hang> {
    HANGS.lock().ok()?.stuck
}

pub fn main_busy_for() -> Option<Duration> {
    let since = BUSY_SINCE_NS.load(Relaxed);
    (since != 0).then(|| Duration::from_nanos(now_ns().saturating_sub(since)))
}

pub(super) fn recent_bytes() -> usize {
    std::mem::size_of::<[Option<Hang>; MAX_HANGS]>()
}

#[cfg(test)]
pub(super) fn clear_hangs() {
    if let Ok(mut hangs) = HANGS.lock() {
        hangs.recent = [None; MAX_HANGS];
        hangs.next = 0;
        hangs.total = 0;
        hangs.queued.clear();
        hangs.queued_ever = 0;
        hangs.still_busy = StillBusyEvents::EMPTY;
        hangs.stuck = None;
    }
}
