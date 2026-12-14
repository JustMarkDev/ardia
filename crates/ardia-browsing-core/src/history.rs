pub const HOUR_MS: i64 = 3_600_000;
pub const DAY_MS: i64 = 24 * HOUR_MS;
pub const HISTORY_RETENTION_MS: i64 = 90 * DAY_MS;
pub const MAX_VISIT_TIMES: usize = 50;
const WIDEST_UTC_OFFSET_MS: i64 = 18 * HOUR_MS;

#[must_use]
pub fn day_start(visited_ms: i64, utc_offset_ms: i64) -> i64 {
    let offset = utc_offset_ms.clamp(-WIDEST_UTC_OFFSET_MS, WIDEST_UTC_OFFSET_MS);
    visited_ms
        .saturating_add(offset)
        .div_euclid(DAY_MS)
        .saturating_mul(DAY_MS)
        .saturating_sub(offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retention_constants_match_expected_durations() {
        assert_eq!(DAY_MS, 86_400_000);
        assert_eq!(HISTORY_RETENTION_MS, 90 * 86_400_000);
        assert_eq!(MAX_VISIT_TIMES, 50);
    }

    #[test]
    fn day_start_buckets_utc_and_offset_timestamps() {
        assert_eq!(day_start(DAY_MS + 12_345, 0), DAY_MS);
        assert_eq!(day_start(-1, 0), -DAY_MS);
        let plus_two = 2 * HOUR_MS;
        assert_eq!(day_start(DAY_MS - HOUR_MS, plus_two), DAY_MS - plus_two);
        let minus_five = -5 * HOUR_MS;
        assert_eq!(day_start(DAY_MS + 2 * HOUR_MS, minus_five), -minus_five);
    }

    #[test]
    fn day_start_clamps_extreme_offsets_without_overflow() {
        assert_eq!(
            day_start(DAY_MS, 100 * HOUR_MS),
            day_start(DAY_MS, WIDEST_UTC_OFFSET_MS)
        );
        assert_eq!(
            day_start(DAY_MS, -100 * HOUR_MS),
            day_start(DAY_MS, -WIDEST_UTC_OFFSET_MS)
        );
        let _ = day_start(i64::MAX, WIDEST_UTC_OFFSET_MS);
        let _ = day_start(i64::MIN, -WIDEST_UTC_OFFSET_MS);
    }
}
