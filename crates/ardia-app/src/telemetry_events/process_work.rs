use serde_json::{Map, Value, json};

mod share;

#[cfg(test)]
use share::check_work_share;
pub use share::{MIN_WORK_WINDOW_MS, ProcessWork, WorkSample, WorkShare, work_share};

pub fn work_fields(share: Option<WorkShare>) -> Map<String, Value> {
    let Some(share) = share else {
        return Map::new();
    };
    let tenths = |n: u64| n as f64 / 10.0;
    Map::from_iter([
        (
            "browser_cpu_pct".to_owned(),
            json!(tenths(share.cpu_tenths_pct)),
        ),
        (
            "browser_wakeups_per_s".to_owned(),
            json!(share.wakeups_tenths_per_s.map(tenths)),
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(at: i64, cpu_us: u64, wakeups: Option<u64>) -> WorkSample {
        WorkSample {
            at,
            work: ProcessWork { cpu_us, wakeups },
        }
    }

    fn old_cpu_pct(cpu_ms: f64, seconds: f64) -> f64 {
        ((cpu_ms / (seconds * 1000.0)) * 1000.0).round() / 10.0
    }

    fn old_wakeups_per_s(wakeups: f64, seconds: f64) -> f64 {
        ((wakeups / seconds) * 10.0).round() / 10.0
    }

    const ATS: [i64; 7] = [
        i64::MIN,
        -1,
        0,
        MIN_WORK_WINDOW_MS - 1,
        MIN_WORK_WINDOW_MS,
        3_600_000,
        i64::MAX,
    ];
    const CPUS: [u64; 6] = [0, 1, 999, 36_000_000, 1 << 40, u64::MAX];
    const WAKEUPS: [Option<u64>; 5] = [None, Some(0), Some(7), Some(360_000), Some(u64::MAX)];

    #[test]
    fn every_pair_of_samples_over_the_edge_grid_keeps_the_share_invariants() {
        for at_before in ATS {
            for at_after in ATS {
                for cpu_before in CPUS {
                    for cpu_after in CPUS {
                        for wake_before in WAKEUPS {
                            for wake_after in WAKEUPS {
                                let before = sample(at_before, cpu_before, wake_before);
                                let after = sample(at_after, cpu_after, wake_after);
                                check_work_share(before, after);
                                let fields = work_fields(work_share(before, after));
                                assert!(
                                    fields.is_empty()
                                        || (fields["browser_cpu_pct"].is_number()
                                            && fields.contains_key("browser_wakeups_per_s"))
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_integer_share_matches_the_old_macos_float_formula() {
        for elapsed_ms in [MIN_WORK_WINDOW_MS, 61_234, 3_600_000, 7_200_001] {
            for cpu_us in (0..=72_000_000_000u64).step_by(123_456_789) {
                for wakeups in [0u64, 1, 59, 3_599, 1_000_000] {
                    let share = work_share(
                        sample(5, 0, Some(0)),
                        sample(5 + elapsed_ms, cpu_us, Some(wakeups)),
                    )
                    .expect("a full window");
                    let seconds = elapsed_ms as f64 / 1000.0;
                    let pct = share.cpu_tenths_pct as f64 / 10.0;
                    assert!(
                        (pct - old_cpu_pct(cpu_us as f64 / 1000.0, seconds)).abs() < 0.10001,
                        "{cpu_us} over {elapsed_ms}"
                    );
                    let rate = share.wakeups_tenths_per_s.expect("known") as f64 / 10.0;
                    assert!(
                        (rate - old_wakeups_per_s(wakeups as f64, seconds)).abs() < 0.10001,
                        "{wakeups} over {elapsed_ms}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_platform_without_wakeup_counters_sends_the_same_fields_with_an_empty_rate() {
        let share = work_share(sample(0, 0, None), sample(3_600_000, 216_000_000, None));
        let fields = work_fields(share);
        assert_eq!(fields["browser_cpu_pct"], json!(6.0));
        assert_eq!(fields["browser_wakeups_per_s"], Value::Null);
        let counted = work_fields(work_share(
            sample(0, 0, Some(0)),
            sample(3_600_000, 216_000_000, Some(36_000)),
        ));
        assert_eq!(
            counted.keys().collect::<Vec<_>>(),
            fields.keys().collect::<Vec<_>>()
        );
        assert_eq!(counted["browser_wakeups_per_s"], json!(10.0));
    }

    #[test]
    fn a_short_window_or_a_clock_that_ran_backwards_sends_nothing() {
        assert!(work_fields(work_share(sample(0, 0, None), sample(59_999, 9, None))).is_empty());
        assert!(work_fields(work_share(sample(0, 9, None), sample(60_000, 8, None))).is_empty());
        assert!(work_fields(work_share(sample(60_000, 0, None), sample(0, 9, None))).is_empty());
    }
}
