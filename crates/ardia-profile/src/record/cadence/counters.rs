use super::{FpsTotals, FrameActivity, FrameSlot, WindowFps};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};

static LAST_COMPLETE: Mutex<[WindowFps; FrameSlot::COUNT]> =
    Mutex::new([WindowFps::EMPTY; FrameSlot::COUNT]);
static COUNTERS: [[CadenceCounters; FrameActivity::ALL.len()]; FrameSlot::COUNT] =
    [const { [const { CadenceCounters::new() }; FrameActivity::ALL.len()] }; FrameSlot::COUNT];

pub(super) fn for_activity(slot: FrameSlot, activity: FrameActivity) -> &'static CadenceCounters {
    &COUNTERS[slot as usize][activity as usize]
}

pub(super) struct CadenceCounters {
    started: AtomicU64,
    completed: AtomicU64,
    elapsed_us: AtomicU64,
    budget_us: AtomicU64,
    missed: AtomicU64,
    dips: AtomicU64,
    displayed: AtomicU64,
}

impl CadenceCounters {
    const fn new() -> Self {
        Self {
            started: AtomicU64::new(0),
            completed: AtomicU64::new(0),
            elapsed_us: AtomicU64::new(0),
            budget_us: AtomicU64::new(0),
            missed: AtomicU64::new(0),
            dips: AtomicU64::new(0),
            displayed: AtomicU64::new(0),
        }
    }

    pub(super) fn record(
        &self,
        gap_us: u64,
        budget_us: u64,
        missed: u64,
        first: bool,
        displayed: bool,
    ) {
        self.started.fetch_add(1, SeqCst);
        self.elapsed_us.fetch_add(gap_us, SeqCst);
        self.budget_us.fetch_add(budget_us, SeqCst);
        if missed != 0 {
            self.missed.fetch_add(missed, SeqCst);
        }
        if first {
            self.dips.fetch_add(1, SeqCst);
        }
        if displayed {
            self.displayed.fetch_add(1, SeqCst);
        }
        self.completed.fetch_add(1, SeqCst);
    }

    fn snapshot(&self) -> Option<FpsTotals> {
        let row = FpsTotals {
            intervals: self.completed.load(SeqCst),
            elapsed_us: self.elapsed_us.load(SeqCst),
            budget_us: self.budget_us.load(SeqCst),
            missed: self.missed.load(SeqCst),
            dips: self.dips.load(SeqCst),
            displayed: self.displayed.load(SeqCst),
        };
        (row.intervals == self.started.load(SeqCst)).then_some(row)
    }

    #[cfg(test)]
    fn reset(&self) {
        for counter in [
            &self.started,
            &self.completed,
            &self.elapsed_us,
            &self.budget_us,
            &self.missed,
            &self.dips,
            &self.displayed,
        ] {
            counter.store(0, SeqCst);
        }
    }
}

pub(crate) fn fps_totals() -> [WindowFps; FrameSlot::COUNT] {
    let mut stats = LAST_COMPLETE.lock();
    for (window, counters) in stats.iter_mut().zip(&COUNTERS) {
        let total = &mut window.total;
        *total = FpsTotals::EMPTY;
        for (row, counter) in window.activity.iter_mut().zip(counters) {
            if let Some(current) = counter.snapshot() {
                *row = current;
            }
            total.intervals += row.intervals;
            total.elapsed_us += row.elapsed_us;
            total.budget_us += row.budget_us;
            total.missed += row.missed;
            total.dips += row.dips;
            total.displayed += row.displayed;
        }
    }
    *stats
}

pub(super) fn bytes() -> usize {
    std::mem::size_of_val(&COUNTERS) + std::mem::size_of_val(&LAST_COMPLETE)
}

#[cfg(test)]
pub(super) fn reset() {
    for counter in COUNTERS.iter().flatten() {
        counter.reset();
    }
    *LAST_COMPLETE.lock() = [WindowFps::EMPTY; FrameSlot::COUNT];
}

#[cfg(test)]
mod tests {
    use super::super::{FrameCadence, report_fps, take_fps_events};
    use super::*;
    use crate::record;
    use std::time::Duration;

    #[test]
    fn copying_stats_cannot_drop_or_duplicate_a_missed_refresh() {
        let _guard = crate::tests::GLOBALS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        record::reset_for_tests();
        let clock = record::freeze_clock(1_000_000);
        report_fps(true);
        let cadence = FrameCadence::new(FrameSlot::Main);
        let submit = |n: u64| {
            cadence.submit(
                Some(Duration::from_millis(10)),
                Some(FrameActivity::Scroll),
                Duration::ZERO,
                Some(n as usize),
            );
            cadence.displayed(n as usize, Duration::from_millis(n * 10));
        };
        submit(1);
        {
            let _snapshot = LAST_COMPLETE.lock();
            submit(3);
        }
        assert_eq!(take_fps_events(0).len(), 1);
        let snapshot = || fps_totals()[FrameSlot::Main as usize];
        let dip = snapshot();
        assert_eq!(dip.total, dip.activity[FrameActivity::Scroll as usize]);
        assert_eq!(
            (dip.total.intervals, dip.total.missed, dip.total.dips),
            (1, 1, 1)
        );
        assert_eq!(snapshot(), dip);
        clock.advance(Duration::from_millis(10));
        submit(4);
        let row = snapshot().total;
        assert_eq!(
            (row.intervals, row.displayed, row.missed, row.dips),
            (2, 2, 1, 1)
        );
        assert_eq!((row.elapsed_us, row.budget_us), (30_000, 20_000));
    }

    #[test]
    fn overlapping_updates_defer_the_whole_row_until_both_finish() {
        let _guard = crate::tests::GLOBALS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        record::reset_for_tests();
        let activity = FrameActivity::Animation as usize;
        let counters = &COUNTERS[FrameSlot::Main as usize][activity];
        let snapshot = || fps_totals()[FrameSlot::Main as usize];
        counters.record(10_000, 10_000, 0, false, true);
        let previous = snapshot();
        counters.started.fetch_add(1, SeqCst);
        counters.elapsed_us.fetch_add(20_000, SeqCst);
        counters.record(10_000, 10_000, 0, false, true);
        assert_eq!(snapshot(), previous);
        counters.budget_us.fetch_add(10_000, SeqCst);
        counters.missed.fetch_add(1, SeqCst);
        counters.dips.fetch_add(1, SeqCst);
        counters.completed.fetch_add(1, SeqCst);
        let current = snapshot();
        assert_eq!(current.total, current.activity[activity]);
        let row = current.total;
        assert_eq!(
            (row.intervals, row.displayed, row.missed, row.dips),
            (3, 2, 1, 1)
        );
        assert_eq!((row.elapsed_us, row.budget_us), (40_000, 30_000));
    }
}
