use crate::busy_tabs::CpuReading;

#[cfg(windows)]
#[path = "windows.rs"]
mod windows;
#[cfg(windows)]
pub use windows::process_tree_footprint_bytes;

#[cfg(not(windows))]
pub fn process_tree_footprint_bytes() -> Option<u64> {
    None
}

pub fn gpu_processes() -> Vec<(i32, Vec<String>)> {
    Vec::new()
}

pub fn sample() -> Option<Vec<CpuReading>> {
    None
}
