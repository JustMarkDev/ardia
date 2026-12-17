pub(super) fn local_offset_ms(now: i64) -> i64 {
    let seconds = (now / 1000) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let filled = unsafe { libc::localtime_r(&seconds, &mut tm) };
    if filled.is_null() {
        0
    } else {
        tm.tm_gmtoff * 1000
    }
}
