use super::super::Usage;

pub fn resource_usage() -> Option<Usage> {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } == 0 {
        #[allow(clippy::useless_conversion)]
        let ms = |t: libc::timeval| t.tv_sec * 1000 + i64::from(t.tv_usec) / 1000;
        return Some(Usage {
            page_ins: usage.ru_majflt,
            block_reads: usage.ru_inblock,
            cpu_ms: ms(usage.ru_utime) + ms(usage.ru_stime),
        });
    }
    None
}

pub fn load_average() -> Option<f64> {
    let mut loads = [0f64; 3];
    if unsafe { libc::getloadavg(loads.as_mut_ptr(), 3) } >= 1 && loads[0] >= 0.0 {
        return Some((loads[0] * 100.0).round() / 100.0);
    }
    None
}
