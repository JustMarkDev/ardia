pub(crate) fn unix_start_us(started_us: i64, boottime_us: i64, unix_us: i64) -> Option<i64> {
    if started_us <= 0 || started_us > boottime_us {
        return None;
    }
    unix_us
        .checked_sub(boottime_us - started_us)
        .filter(|us| *us > 0)
}
