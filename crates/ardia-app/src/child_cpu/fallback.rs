use crate::busy_tabs::CpuReading;

#[cfg(windows)]
#[path = "windows.rs"]
mod windows;
#[cfg(windows)]
pub use windows::process_tree_footprint_bytes;

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::process_tree_footprint_bytes;

#[cfg(not(any(windows, target_os = "linux")))]
pub fn process_tree_footprint_bytes() -> Option<u64> {
    None
}

pub fn gpu_processes() -> Vec<(i32, Vec<String>)> {
    Vec::new()
}

pub fn sample_with_footprint() -> (Option<Vec<CpuReading>>, Option<u64>) {
    (sample(), None)
}

pub fn sample() -> Option<Vec<CpuReading>> {
    None
}
