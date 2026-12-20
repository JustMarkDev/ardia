use crate::telemetry_events::Usage;

fn own_rusage() -> Option<libc::rusage> {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    (unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } == 0).then_some(usage)
}

fn timeval_us(time: libc::timeval) -> Option<u64> {
    let seconds = u64::try_from(time.tv_sec).ok()?;
    let micros = u64::try_from(time.tv_usec).ok()?;
    seconds.checked_mul(1_000_000)?.checked_add(micros)
}

pub fn process_cpu_us() -> Option<u64> {
    let usage = own_rusage()?;
    timeval_us(usage.ru_utime)?.checked_add(timeval_us(usage.ru_stime)?)
}

pub fn resource_usage() -> Option<Usage> {
    let usage = own_rusage()?;
    let cpu_us = timeval_us(usage.ru_utime)?.checked_add(timeval_us(usage.ru_stime)?)?;
    #[allow(clippy::useless_conversion)]
    Some(Usage {
        page_ins: Some(i64::from(usage.ru_majflt)),
        block_reads: Some(i64::from(usage.ru_inblock)),
        cpu_ms: i64::try_from(cpu_us / 1000).ok()?,
    })
}

pub fn load_average() -> Option<f64> {
    let mut loads = [0f64; 3];
    if unsafe { libc::getloadavg(loads.as_mut_ptr(), 3) } >= 1 && loads[0] >= 0.0 {
        return Some((loads[0] * 100.0).round() / 100.0);
    }
    None
}
