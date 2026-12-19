#[path = "now.rs"]
mod now;
use now::unix_now_us;

use crate::platform::uptime::unix_start_us;
use crate::premain::{Premain, elapsed_ms, stat_start_ticks, ticks_to_us};

fn linux_process_times_us() -> Option<(i64, i64)> {
    let stat = crate::posix::read_lossy("/proc/self/stat")?;
    let per_second = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).ok()?;
    let started_us = ticks_to_us(stat_start_ticks(&stat)?, per_second)?;
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut now) } != 0 {
        return None;
    }
    #[allow(clippy::useless_conversion)]
    let now_us = i64::from(now.tv_sec) * 1_000_000 + i64::from(now.tv_nsec) / 1000;
    Some((started_us, now_us))
}

pub fn sample(cpu_ms: Option<i64>) -> Option<Premain> {
    let (started_us, now_us) = linux_process_times_us()?;
    let wall_ms = elapsed_ms(started_us, now_us)?;
    Some(Premain { wall_ms, cpu_ms })
}

pub(crate) fn process_start_us() -> Option<i64> {
    let (started_us, now_us) = linux_process_times_us()?;
    unix_start_us(started_us, now_us, unix_now_us()?)
}
