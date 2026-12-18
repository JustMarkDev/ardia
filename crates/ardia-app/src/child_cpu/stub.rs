use crate::busy_tabs::CpuReading;

pub fn gpu_processes() -> Vec<(i32, Vec<String>)> {
    Vec::new()
}

pub fn sample_with_footprint() -> (Option<Vec<CpuReading>>, Option<u64>) {
    (sample(), None)
}

pub fn sample() -> Option<Vec<CpuReading>> {
    None
}
