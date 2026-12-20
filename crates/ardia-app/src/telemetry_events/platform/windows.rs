use crate::telemetry_events::Usage;

pub fn process_cpu_us() -> Option<u64> {
    crate::platform::premain::process_cpu_us()
}

pub fn resource_usage() -> Option<Usage> {
    Some(Usage {
        page_ins: None,
        block_reads: None,
        cpu_ms: i64::try_from(process_cpu_us()? / 1000).ok()?,
    })
}

pub fn load_average() -> Option<f64> {
    None
}
