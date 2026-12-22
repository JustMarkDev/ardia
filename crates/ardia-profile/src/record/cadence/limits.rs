use parking_lot::Mutex;

const VISIBLE_STUTTER_MISSED_REFRESHES: u64 = 4;
pub(super) const VISIBLE_SLOW_FRAME_WORK_NS: u64 = 33_000_000;
const WINDOW_NS: u64 = 60_000_000_000;
const PER_WINDOW: usize = 6;
static LIMITS: Mutex<[ReportLimit; 2]> = Mutex::new([ReportLimit::EMPTY; 2]);

#[derive(Clone, Copy)]
struct ReportLimit {
    admitted_ns: [u64; PER_WINDOW],
    next: usize,
    filled: usize,
    skipped: u64,
    period: u64,
}

impl ReportLimit {
    const EMPTY: Self = Self {
        admitted_ns: [0; PER_WINDOW],
        next: 0,
        filled: 0,
        skipped: 0,
        period: 0,
    };

    fn admit(&mut self, now_ns: u64, period: u64) -> Option<u64> {
        if self.period != period {
            self.period = period;
            self.skipped = 0;
        }
        if self.filled == PER_WINDOW
            && now_ns.saturating_sub(self.admitted_ns[self.next]) < WINDOW_NS
        {
            self.skipped = self.skipped.saturating_add(1);
            return None;
        }
        self.admitted_ns[self.next] = now_ns;
        self.next = (self.next + 1) % PER_WINDOW;
        self.filled = (self.filled + 1).min(PER_WINDOW);
        Some(std::mem::take(&mut self.skipped))
    }
}

pub(super) fn stutter_becomes_visible(burst_missed: u64, just_missed: u64) -> bool {
    burst_missed >= VISIBLE_STUTTER_MISSED_REFRESHES
        && burst_missed - just_missed < VISIBLE_STUTTER_MISSED_REFRESHES
}

pub(super) fn admit(missed_refresh: bool, now_ns: u64, period: u64) -> Option<u64> {
    LIMITS.lock()[usize::from(missed_refresh)].admit(now_ns, period)
}

#[cfg(test)]
pub(super) fn reset() {
    *LIMITS.lock() = [ReportLimit::EMPTY; 2];
}

pub(super) fn bytes() -> usize {
    std::mem::size_of_val(&LIMITS)
}

#[cfg(test)]
mod tests {
    use super::super::{
        FrameActivity, FrameCadence, FrameSlot, fps_totals, report_fps, take_fps_events,
    };
    use super::*;
    use crate::TELEMETRY_INTERVAL;
    use crate::record::{self, FrozenClock};
    use crate::report::{FPS_EVENT, SLOW_FRAME_EVENT, Telemetry};
    use std::time::Duration;

    const BUDGET: Duration = Duration::from_nanos(8_333_333);

    fn animate(clock: &FrozenClock, cadence: &FrameCadence, refreshes: u32) {
        clock.advance(BUDGET * refreshes);
        cadence.submit(
            Some(BUDGET),
            Some(FrameActivity::Animation),
            Duration::ZERO,
            None,
        );
    }

    fn click(clock: &FrozenClock, cadence: &FrameCadence, work_ms: u64) {
        let work = Duration::from_millis(work_ms);
        cadence.submit_frame(
            Some(BUDGET),
            FrameActivity::Click,
            false,
            None,
            (clock.now()..clock.advance(work), work),
            None,
        );
    }

    #[test]
    fn only_visible_stutters_are_reported_while_the_totals_count_every_miss() {
        let _guard = crate::tests::GLOBALS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        record::reset_for_tests();
        let clock = record::freeze_clock(1_000_000);
        report_fps(true);
        let cadence = FrameCadence::new(FrameSlot::Main);
        for refreshes in [1, 2, 1, 1, 1] {
            animate(&clock, &cadence, refreshes);
        }
        assert!(take_fps_events(0).is_empty());
        cadence.end_demand();
        click(&clock, &cadence, 12);
        assert!(take_fps_events(0).is_empty());
        animate(&clock, &cadence, 1);
        animate(&clock, &cadence, 5);
        let drops = take_fps_events(0);
        assert_eq!(drops.len(), 1);
        assert_eq!(drops[0].0, FPS_EVENT);
        assert_eq!(drops[0].1["missed_refreshes"], 4);
        cadence.end_demand();
        click(&clock, &cadence, 40);
        let slow = take_fps_events(0);
        assert_eq!(slow.len(), 1);
        assert_eq!(slow[0].0, SLOW_FRAME_EVENT);
        assert_eq!(slow[0].1["work_us"], 40_000);
        let row = fps_totals()[FrameSlot::Main as usize].total;
        assert_eq!((row.missed, row.dips), (5, 2));
    }

    #[test]
    fn a_long_stutter_that_starts_small_is_reported_once_when_it_reaches_four_misses() {
        let _guard = crate::tests::GLOBALS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        record::reset_for_tests();
        let clock = record::freeze_clock(1_000_000);
        report_fps(true);
        let cadence = FrameCadence::new(FrameSlot::Main);
        for (steps, total) in [
            (&[1, 2, 2, 1, 2, 2, 2, 12][..], 4),
            (&[1, 2, 11, 2, 2, 2, 2][..], 11),
        ] {
            cadence.end_demand();
            let mut reported = Vec::new();
            for refreshes in steps {
                animate(&clock, &cadence, *refreshes);
                reported.extend(take_fps_events(0));
            }
            assert_eq!(reported.len(), 1, "{steps:?}");
            assert_eq!(reported[0].1["missed_refreshes"], total);
        }
        let row = fps_totals()[FrameSlot::Main as usize].total;
        assert_eq!((row.missed, row.dips), (31, 2));
    }

    #[test]
    fn a_small_slow_frame_does_not_hide_a_long_one_right_after_it() {
        let _guard = crate::tests::GLOBALS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        record::reset_for_tests();
        let clock = record::freeze_clock(1_000_000);
        report_fps(true);
        let cadence = FrameCadence::new(FrameSlot::Main);
        for work_ms in [12, 40, 40] {
            click(&clock, &cadence, work_ms);
        }
        let slow = take_fps_events(0);
        assert_eq!(slow.len(), 1);
        assert_eq!(slow[0].1["work_us"], 40_000);
    }

    #[test]
    fn a_new_sharing_period_neither_refills_the_limit_nor_inherits_a_skipped_count() {
        let _guard = crate::tests::GLOBALS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        record::reset_for_tests();
        let clock = record::freeze_clock(1_000_000);
        let mut reporter = Telemetry::new(clock.now());
        let mut tick = |epoch| reporter.tick(epoch, clock.now(), TELEMETRY_INTERVAL);
        let cadence = FrameCadence::new(FrameSlot::Main);
        let stutter = || {
            cadence.end_demand();
            animate(&clock, &cadence, 1);
            animate(&clock, &cadence, 5);
        };
        assert!(tick(Some("a")).is_empty());
        for _ in 0..8 {
            stutter();
        }
        assert_eq!(tick(Some("a")).len(), PER_WINDOW);
        assert!(tick(None).is_empty());
        assert!(tick(Some("b")).is_empty());
        stutter();
        assert!(tick(Some("b")).is_empty());
        clock.advance(Duration::from_secs(61));
        assert!(tick(Some("c")).is_empty());
        stutter();
        let events = tick(Some("c"));
        assert_eq!(events.len(), 1);
        assert!(!events[0].1.contains_key("skipped_reports"));
    }

    #[test]
    fn the_minute_runs_from_when_a_report_is_made_not_from_when_its_frame_began() {
        let _guard = crate::tests::GLOBALS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        record::reset_for_tests();
        let clock = record::freeze_clock(1_000_000);
        report_fps(true);
        let cadence = FrameCadence::new(FrameSlot::Main);
        for work_ms in [30_000, 40, 40, 40, 40, 40] {
            click(&clock, &cadence, work_ms);
            clock.advance(Duration::from_millis(110));
        }
        assert_eq!(take_fps_events(0).len(), PER_WINDOW);
        clock.advance(Duration::from_secs(31));
        click(&clock, &cadence, 40);
        assert!(take_fps_events(0).is_empty());
        clock.advance(Duration::from_secs(30));
        click(&clock, &cadence, 40);
        let events = take_fps_events(0);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].1["skipped_reports"], 1);
    }
}
