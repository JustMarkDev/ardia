#![cfg(any(target_os = "macos", test))]

use std::sync::atomic::{
    AtomicU64,
    Ordering::{Acquire, Relaxed, Release, SeqCst},
};

use crate::freeze;
use crate::names::{FrameMetric, FrameSlot, Span};
use crate::record::{
    CULPRIT, CULPRIT_US, Culprit, Deciding, INPUT_WAIT_NS, LABELS, SPANS, began_in_period,
    current_period, current_span, now_ns,
};

use super::{BUSY_SINCE_NS, HANGS, Hang, REPORTED_UNTIL_NS, STALL_FLOOR_US, stall};

pub const MAX_STILL_BUSY_EVENTS: usize = 2;
pub(in crate::record) static BUSY_PERIOD: AtomicU64 = AtomicU64::new(0);

pub(super) struct StillBusyEvents {
    queued_ever: usize,
}

impl StillBusyEvents {
    pub(super) const EMPTY: Self = Self { queued_ever: 0 };
}

impl Culprit {
    fn decode(raw: u32) -> Option<Self> {
        let low = raw & 0xffff;
        match raw & !0xffff {
            Self::SPAN => Span::from_index(low as usize).map(Culprit::Span),
            Self::FRAME => FrameSlot::from_index(low as usize).map(Culprit::Frame),
            Self::LABEL => Some(Culprit::Label(low)),
            _ => None,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Culprit::Span(span) => span.name(),
            Culprit::Frame(slot) => slot.trace_name(FrameMetric::Frame),
            Culprit::Label(index) => label(index).unwrap_or("unknown"),
        }
    }
}

pub(in crate::record) fn take_culprit() -> Option<Culprit> {
    CULPRIT_US.store(0, Relaxed);
    Culprit::decode(CULPRIT.swap(0, Relaxed))
}

fn label(index: u32) -> Option<&'static str> {
    LABELS.lock().ok()?.get(index as usize).copied()
}

#[cfg(target_os = "macos")]
pub(crate) fn main_busy_began_now() {
    main_busy_began_reading(now_ns, |_| now_ns());
}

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
            crate::record::period_began_at(began);
            began
        },
        |at| at,
    );
    began
}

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
    if hangs.still_busy.queued_ever >= MAX_STILL_BUSY_EVENTS {
        return;
    }
    hangs.still_busy.queued_ever += 1;
    hangs.queued.push(hang);
    drop(hangs);
    drop(deciding);
    crate::wake_reporter();
}

fn culprit_so_far() -> &'static str {
    Culprit::decode(CULPRIT.load(Relaxed))
        .map(Culprit::name)
        .or_else(|| current_span().map(Span::name))
        .unwrap_or("unattributed")
}
