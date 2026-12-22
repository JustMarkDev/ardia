use std::sync::atomic::{
    AtomicU64,
    Ordering::{Acquire, Relaxed, Release, SeqCst},
};

use crate::freeze;
use crate::names::{FrameMetric, FrameSlot, Span};
use crate::record::{
    CULPRIT, CULPRIT_US, Culprit, Deciding, INPUT_WAIT_NS, LABELS, LAST_ACTION, LAST_DONE,
    LAST_INPUT_NS, PERIOD_STARTED_NS, SPANS, began_in_period, current_period, current_span,
};

use super::{
    BUSY_SINCE_NS, HANGS, Hang, Hangs, LONGEST_PAUSE_US, REPORTED_UNTIL_NS, STALL_FLOOR_US, stall,
};

pub const MAX_STILL_BUSY_EVENTS: usize = 2;
pub(in crate::platform::record) static BUSY_PERIOD: AtomicU64 = AtomicU64::new(0);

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

pub(in crate::platform::record) fn take_culprit() -> Option<Culprit> {
    CULPRIT_US.store(0, Relaxed);
    Culprit::decode(CULPRIT.swap(0, Relaxed))
}

fn label(index: u32) -> Option<&'static str> {
    LABELS.lock().ok()?.get(index as usize).copied()
}

pub(crate) fn main_busy_began_reading(clock: impl FnOnce() -> u64, after: impl FnOnce(u64) -> u64) {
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
            began = crate::record::now_ns();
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
    if us >= STALL_FLOOR_US {
        LONGEST_PAUSE_US.fetch_max(us, Relaxed);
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
    keep_ongoing(since_ns, now_ns, captured, |hangs, hang| {
        let reports = hangs.still_busy.queued_ever < MAX_STILL_BUSY_EVENTS;
        if reports {
            hangs.still_busy.queued_ever += 1;
            hangs.queued.push(hang);
            hangs.stuck = None;
        }
        reports
    });
}

pub(crate) fn main_stuck(since_ns: u64, now_ns: u64, captured: freeze::Captured) {
    keep_ongoing(since_ns, now_ns, captured, |hangs, hang| {
        let unreported =
            BUSY_SINCE_NS.load(SeqCst) == since_ns && since_ns >= REPORTED_UNTIL_NS.load(Relaxed);
        if unreported {
            hangs.stuck = Some(hang);
        }
        unreported
    });
}

fn keep_ongoing(
    since_ns: u64,
    now_ns: u64,
    captured: freeze::Captured,
    keep: impl FnOnce(&mut Hangs, Hang) -> bool,
) {
    let period = BUSY_PERIOD.load(Relaxed);
    let culprit = culprit_so_far();
    let input_wait_us = INPUT_WAIT_NS.load(Relaxed) / 1_000;
    std::sync::atomic::fence(Acquire);
    if BUSY_SINCE_NS.load(Relaxed) != since_ns {
        return;
    }
    let mut hang = Hang {
        at_ns: since_ns,
        us: now_ns.saturating_sub(since_ns) / 1_000,
        culprit,
        input_wait_us,
        app_active: captured.app_active,
        samples: captured.samples,
        stack: captured.stack,
        late_stack: captured.late_stack,
        wait: captured.wait,
        leaf_samples: captured.leaf_samples,
        load: captured.load,
        ongoing: true,
        ..Hang::default()
    };
    attribute(&mut hang);
    let Some(deciding) = Deciding::begin() else {
        return;
    };
    if !began_in_period(since_ns, period) {
        return;
    }
    let Ok(mut hangs) = HANGS.lock() else {
        return;
    };
    let kept = keep(&mut hangs, hang);
    drop(hangs);
    drop(deciding);
    if kept {
        crate::wake_reporter();
    }
}

fn unstamped(raw: u64) -> (Option<Culprit>, u64) {
    (
        Culprit::decode((raw >> 32) as u32),
        raw & u64::from(u32::MAX),
    )
}

fn this_period(raw: u64, period_started_ms: u64) -> (Option<Culprit>, u64) {
    match unstamped(raw) {
        (Some(culprit), ms) if ms >= period_started_ms => (Some(culprit), ms),
        _ => (None, 0),
    }
}

pub(super) fn attribute(hang: &mut Hang) {
    let period_started_ns = PERIOD_STARTED_NS.load(Relaxed);
    let period_started_ms = period_started_ns / 1_000_000;
    let start_ms = hang.at_ns / 1_000_000;
    let end_ms = hang.at_ns.saturating_add(hang.us.saturating_mul(1_000)) / 1_000_000;
    let (done, done_ms) = this_period(LAST_DONE.load(Relaxed), period_started_ms);
    hang.last_activity = done.map_or("none", Culprit::name);
    hang.unmeasured_ms = unmeasured_tail_ms(start_ms, end_ms, done.map(|_| done_ms));
    let (action, action_ms) = this_period(LAST_ACTION.load(Relaxed), period_started_ms);
    hang.last_action = action.map_or("none", Culprit::name);
    hang.last_action_ago_ms = action.map(|_| start_ms.saturating_sub(action_ms));
    let input_ns = LAST_INPUT_NS.load(Relaxed);
    hang.input_ago_ms = (input_ns != 0 && input_ns >= period_started_ns)
        .then(|| hang.at_ns.saturating_sub(input_ns) / 1_000_000);
}

fn culprit_so_far() -> &'static str {
    Culprit::decode(CULPRIT.load(Relaxed))
        .map(Culprit::name)
        .or_else(|| current_span().map(Span::name))
        .unwrap_or("unattributed")
}

fn unmeasured_tail_ms(start_ms: u64, end_ms: u64, done_ms: Option<u64>) -> u64 {
    end_ms.saturating_sub(done_ms.map_or(start_ms, |done| done.max(start_ms)))
}

#[cfg(any(test, kani))]
fn check_unmeasured_tail(start_ms: u64, length_ms: u64, done_ms: Option<u64>) {
    let end_ms = start_ms.saturating_add(length_ms);
    let tail = unmeasured_tail_ms(start_ms, end_ms, done_ms);
    assert!(tail <= end_ms - start_ms);
    match done_ms {
        Some(done) if done > start_ms => assert_eq!(tail, end_ms.saturating_sub(done)),
        _ => assert_eq!(tail, end_ms - start_ms),
    }
}

#[cfg(kani)]
#[kani::proof]
fn an_unmeasured_tail_never_outgrows_its_freeze() {
    check_unmeasured_tail(kani::any(), kani::any(), kani::any());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_edge_keeps_the_unmeasured_tail_inside_its_freeze() {
        let edges = [
            0,
            1,
            399,
            400,
            10_000,
            u64::from(u32::MAX),
            u64::MAX - 1,
            u64::MAX,
        ];
        for start in edges {
            for length in edges {
                check_unmeasured_tail(start, length, None);
                for done in edges {
                    check_unmeasured_tail(start, length, Some(done));
                }
            }
        }
    }

    #[test]
    fn a_stamp_keeps_its_culprit_and_saturates_its_millisecond() {
        for (culprit, at_ns) in [
            (Culprit::Span(Span::OmniboxQuery), 1_234_000_000),
            (Culprit::Frame(FrameSlot::Main), 0),
            (Culprit::Label(511), u64::MAX),
        ] {
            let (decoded, ms) = unstamped(crate::record::stamped(culprit, at_ns));
            assert_eq!(decoded, Some(culprit));
            assert_eq!(ms, (at_ns / 1_000_000).min(u64::from(u32::MAX)));
        }
        assert_eq!(unstamped(0), (None, 0));
    }
}
