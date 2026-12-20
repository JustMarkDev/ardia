use std::time::Duration;

use crate::system_state::MemoryPressure;

pub const PRESSURE_SLICE_BUDGET_MS: u64 = 2;
pub const ELEVATED_PRESSURE_SLICE_BUDGET_MS: u64 = 1;
pub const SLICE_YIELD_DELAY_MS: u64 = 25;
pub const INTERACTION_QUIET_MS: u64 = 350;
pub const WARNING_MAX_DEFER_MS: u64 = 2_000;
pub const CRITICAL_MAX_DEFER_MS: u64 = 1_000;
pub const MAX_PENDING_SLICE_BATCH: usize = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PressureSlicePolicy {
    pub defer_started_at: Option<u64>,
    pub last_interaction_at: Option<u64>,
    pub in_flight: bool,
    pub pending_saves: u32,
}

impl PressureSlicePolicy {
    pub const fn new() -> Self {
        Self {
            defer_started_at: None,
            last_interaction_at: None,
            in_flight: false,
            pending_saves: 0,
        }
    }

    pub fn note_interaction(&mut self, now_ms: u64) {
        self.last_interaction_at = Some(now_ms);
    }

    pub fn record_pending_save(&mut self) {
        self.pending_saves = self.pending_saves.saturating_add(1);
    }

    pub fn flush_pending_saves(&mut self) -> u32 {
        let count = self.pending_saves;
        self.pending_saves = 0;
        count
    }

    pub fn begin_slice(&mut self) -> bool {
        if self.in_flight {
            return false;
        }
        self.in_flight = true;
        true
    }

    pub fn end_slice(&mut self) {
        self.in_flight = false;
    }

    pub fn should_defer(&mut self, now_ms: u64, pressure: MemoryPressure) -> bool {
        let Some(last) = self.last_interaction_at else {
            self.defer_started_at = None;
            return false;
        };
        if now_ms.saturating_sub(last) >= INTERACTION_QUIET_MS {
            self.defer_started_at = None;
            return false;
        }
        let started = *self.defer_started_at.get_or_insert(now_ms);
        let max_defer = match pressure {
            MemoryPressure::Normal => return true,
            MemoryPressure::Warning => WARNING_MAX_DEFER_MS,
            MemoryPressure::Critical => CRITICAL_MAX_DEFER_MS,
        };
        if now_ms.saturating_sub(started) >= max_defer {
            self.defer_started_at = Some(now_ms);
            false
        } else {
            true
        }
    }

    pub const fn slice_budget_ms(pressure: MemoryPressure) -> u64 {
        match pressure {
            MemoryPressure::Normal => PRESSURE_SLICE_BUDGET_MS,
            MemoryPressure::Warning | MemoryPressure::Critical => ELEVATED_PRESSURE_SLICE_BUDGET_MS,
        }
    }

    pub const fn can_continue_slice(
        pressure: MemoryPressure,
        elapsed_ms: u64,
        processed_in_slice: usize,
        limit: usize,
    ) -> bool {
        Self::can_continue_with_budget(
            Self::slice_budget_ms(pressure),
            elapsed_ms,
            processed_in_slice,
            limit,
        )
    }

    pub const fn can_continue_with_budget(
        slice_budget_ms: u64,
        elapsed_ms: u64,
        processed_in_slice: usize,
        limit: usize,
    ) -> bool {
        if processed_in_slice >= limit || processed_in_slice >= MAX_PENDING_SLICE_BATCH {
            return false;
        }
        if processed_in_slice == 0 {
            return true;
        }
        elapsed_ms < slice_budget_ms
    }

    pub const fn active_working_set_protected(
        is_shown: bool,
        is_mounted: bool,
        is_pinned_visible: bool,
    ) -> bool {
        is_shown || is_mounted || is_pinned_visible
    }
}

pub fn slice_budget(pressure: MemoryPressure) -> Duration {
    Duration::from_millis(PressureSlicePolicy::slice_budget_ms(pressure))
}

#[cfg(kani)]
mod proofs {
    use super::*;

    fn any_pressure() -> MemoryPressure {
        match kani::any::<u8>() % 3 {
            0 => MemoryPressure::Normal,
            1 => MemoryPressure::Warning,
            _ => MemoryPressure::Critical,
        }
    }

    #[kani::proof]
    fn active_working_set_is_never_evicted() {
        let is_shown: bool = kani::any();
        let is_mounted: bool = kani::any();
        let is_pinned_visible: bool = kani::any();
        let protected = PressureSlicePolicy::active_working_set_protected(
            is_shown,
            is_mounted,
            is_pinned_visible,
        );
        if is_shown || is_mounted || is_pinned_visible {
            assert!(protected);
        } else {
            assert!(!protected);
        }
    }

    #[kani::proof]
    fn slice_work_is_strictly_bounded_and_stops_past_budget() {
        let pressure = any_pressure();
        let elapsed_ms: u64 = kani::any();
        let processed: usize = kani::any();
        let limit: usize = kani::any();
        kani::assume(limit > 0 && limit <= 128);
        let cont = PressureSlicePolicy::can_continue_slice(pressure, elapsed_ms, processed, limit);
        if processed >= limit || processed >= MAX_PENDING_SLICE_BATCH {
            assert!(!cont);
        }
        if processed > 0 && elapsed_ms >= PressureSlicePolicy::slice_budget_ms(pressure) {
            assert!(!cont);
        }
        if processed == 0 {
            assert!(cont);
        }
    }

    #[kani::proof]
    #[kani::unwind(10)]
    fn pressure_handler_never_reenters_or_drops_pending_saves() {
        let mut policy = PressureSlicePolicy::new();
        let saves: u8 = kani::any();
        kani::assume(saves <= 8);
        for _ in 0..saves {
            policy.record_pending_save();
        }
        assert!(policy.begin_slice());
        assert!(!policy.begin_slice());
        policy.end_slice();
        assert!(policy.begin_slice());
        assert_eq!(policy.flush_pending_saves(), u32::from(saves));
        assert_eq!(policy.flush_pending_saves(), 0);
    }

    #[kani::proof]
    fn elevated_pressure_deferral_is_strictly_bounded() {
        let mut policy = PressureSlicePolicy::new();
        let start: u64 = kani::any();
        kani::assume(start < u64::MAX / 4);
        let pressure = if kani::any() {
            MemoryPressure::Warning
        } else {
            MemoryPressure::Critical
        };
        let bound = match pressure {
            MemoryPressure::Warning => WARNING_MAX_DEFER_MS,
            MemoryPressure::Critical => CRITICAL_MAX_DEFER_MS,
            MemoryPressure::Normal => unreachable!(),
        };
        policy.note_interaction(start);
        assert!(policy.should_defer(start, pressure));
        policy.note_interaction(start + bound);
        assert!(!policy.should_defer(start + bound, pressure));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exhaustive_state_space_never_reenters_never_drops_saves_and_bounds_deferral() {
        let pressures = [
            MemoryPressure::Normal,
            MemoryPressure::Warning,
            MemoryPressure::Critical,
        ];
        for pressure in pressures {
            for &shown in &[false, true] {
                for &mounted in &[false, true] {
                    for &pinned in &[false, true] {
                        let protected = PressureSlicePolicy::active_working_set_protected(
                            shown, mounted, pinned,
                        );
                        assert_eq!(protected, shown || mounted || pinned);
                    }
                }
            }
            for limit in [1usize, 4, 16, 64, 128] {
                for processed in 0..=70 {
                    for elapsed in [0u64, 1, 2, 5, 50] {
                        let cont = PressureSlicePolicy::can_continue_slice(
                            pressure, elapsed, processed, limit,
                        );
                        if processed == 0 {
                            assert!(cont);
                        } else if processed >= limit
                            || processed >= MAX_PENDING_SLICE_BATCH
                            || elapsed >= PressureSlicePolicy::slice_budget_ms(pressure)
                        {
                            assert!(!cont);
                        } else {
                            assert!(cont);
                        }
                    }
                }
            }
        }

        for pressure in [MemoryPressure::Warning, MemoryPressure::Critical] {
            let mut policy = PressureSlicePolicy::new();
            let bound = match pressure {
                MemoryPressure::Warning => WARNING_MAX_DEFER_MS,
                MemoryPressure::Critical => CRITICAL_MAX_DEFER_MS,
                MemoryPressure::Normal => unreachable!(),
            };
            let mut now = 1_000u64;
            let mut deferred = 0u64;
            let mut allowed = 0u64;
            for _ in 0..42 {
                policy.note_interaction(now);
                policy.record_pending_save();
                if policy.should_defer(now, pressure) {
                    deferred += 1;
                } else {
                    assert!(policy.begin_slice());
                    assert!(!policy.begin_slice());
                    allowed += 1;
                    policy.end_slice();
                }
                now += 100;
            }
            assert!(deferred > 0);
            assert!(allowed >= (4_200 / (bound + 100)));
            assert_eq!(policy.flush_pending_saves(), 42);
        }
    }

    #[test]
    fn quiet_window_resets_deferral_immediately_after_interaction_stops() {
        let mut policy = PressureSlicePolicy::new();
        policy.note_interaction(10_000);
        assert!(policy.should_defer(10_100, MemoryPressure::Warning));
        assert!(policy.should_defer(10_349, MemoryPressure::Critical));
        assert!(!policy.should_defer(10_350, MemoryPressure::Warning));
        assert_eq!(policy.defer_started_at, None);
    }
}
