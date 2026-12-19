use std::sync::OnceLock;
use std::time::Duration;

use crate::plugins::v3::inspector::proc_stats::Sample;

#[allow(deprecated)]
fn ticks_to_nanos() -> f64 {
    static RATIO: OnceLock<f64> = OnceLock::new();
    *RATIO.get_or_init(|| {
        let mut info = libc::mach_timebase_info { numer: 0, denom: 0 };
        let read = unsafe { libc::mach_timebase_info(&mut info) };
        if read != 0 || info.denom == 0 {
            1.0
        } else {
            f64::from(info.numer) / f64::from(info.denom)
        }
    })
}

pub fn sample(pid: u32) -> Option<Sample> {
    let pid = i32::try_from(pid).ok().filter(|pid| *pid > 0)?;
    let mut info: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_taskinfo>() as i32;
    let read =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTASKINFO, 0, (&raw mut info).cast(), size) };
    if read != size {
        return None;
    }
    let ticks = info.pti_total_user.saturating_add(info.pti_total_system);
    let nanos = (ticks as f64 * ticks_to_nanos()).max(0.0);
    Some(Sample {
        cpu_time: Duration::from_nanos(nanos.min(u64::MAX as f64) as u64),
        rss_bytes: info.pti_resident_size,
    })
}
