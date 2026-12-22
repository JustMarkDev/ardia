use super::*;

impl SpanGuard {
    pub(crate) fn began_ns(&self) -> u64 {
        self.start.map_or(0, ns_at)
    }
}

impl Opening {
    pub(crate) fn began_ns(&self) -> u64 {
        self.started_ns
    }
}

pub(crate) fn keystroke_began_ns() -> u64 {
    KEY_STARTED_NS.load(Relaxed)
}

pub(crate) fn period_began_at(ns: u64) {
    PERIOD_STARTED_NS.store(ns, Relaxed);
    PERIOD.fetch_add(1, Release);
}

pub(crate) struct FrozenClock;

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

impl Drop for FrozenClock {
    fn drop(&mut self) {
        TEST_CLOCK_NS.store(0, Relaxed);
    }
}

pub(crate) fn freeze_clock(at_ns: u64) -> FrozenClock {
    base();
    TEST_CLOCK_NS.store(at_ns.max(1), Relaxed);
    FrozenClock
}

pub(crate) fn has_culprit() -> bool {
    CULPRIT.load(Relaxed) != 0 || CULPRIT_US.load(Relaxed) != 0
}

pub(crate) fn reset_for_tests() {
    cadence::reset();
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
    frames::clear_windows();
    for stats in INPUT_STATS.iter().flatten() {
        stats.late.store(0, Relaxed);
        for band in &stats.bands {
            band.store(0, Relaxed);
        }
    }
    for stall in &STALLS {
        stall.store(0, Relaxed);
    }
    forget_attribution();
    LONGEST_STALL_US.store(0, Relaxed);
    hangs::LONGEST_PAUSE_US.store(0, Relaxed);
    PERIOD_LONGEST_STALL_US.store(0, Relaxed);
    PERIOD_STARTED_NS.store(0, Relaxed);
    PERIOD.store(0, Release);
    BUSY_SINCE_NS.store(0, Relaxed);
    hangs::BUSY_PERIOD.store(0, Relaxed);
    CURRENT_SPAN.store(NO_SPAN, Relaxed);
    hangs::take_culprit();
    KEY_STARTED_NS.store(0, Relaxed);
    KEY_PERIOD.store(0, Relaxed);
    LAST_ACTIVE_NS.store(0, Relaxed);
    hangs::REPORTED_UNTIL_NS.store(0, Relaxed);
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
    hangs::clear_hangs();
    crate::freeze::reset_for_tests();
    crate::reset_telemetry_for_tests();
    #[cfg(debug_assertions)]
    crate::strict::reset_for_tests();
}
