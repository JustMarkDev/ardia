use std::time::Duration;

use crate::plugins::v3::inspector::proc_stats::{Sample, parse_linux_stat, parse_linux_statm};

fn positive(value: libc::c_long) -> Option<u64> {
    u64::try_from(value).ok().filter(|value| *value > 0)
}

pub fn sample(pid: u32) -> Option<Sample> {
    let stat = crate::posix::read_lossy(format!("/proc/{pid}/stat"))?;
    let statm = crate::posix::read_lossy(format!("/proc/{pid}/statm"))?;
    let (utime, stime) = parse_linux_stat(&stat)?;
    let pages = parse_linux_statm(&statm)?;
    let ticks_per_second = positive(unsafe { libc::sysconf(libc::_SC_CLK_TCK) })?;
    let page_bytes = positive(unsafe { libc::sysconf(libc::_SC_PAGESIZE) })?;
    let ticks = u128::from(utime) + u128::from(stime);
    let nanos = ticks * 1_000_000_000 / u128::from(ticks_per_second);
    Some(Sample {
        cpu_time: Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX)),
        rss_bytes: pages.saturating_mul(page_bytes),
    })
}
