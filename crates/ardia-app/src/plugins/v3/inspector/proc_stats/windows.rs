use std::time::Duration;

use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::plugins::v3::inspector::proc_stats::Sample;

struct Opened(HANDLE);

impl Drop for Opened {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

fn hundreds_of_nanos(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

pub fn sample(pid: u32) -> Option<Sample> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let process = Opened(handle);
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let timed =
        unsafe { GetProcessTimes(process.0, &mut created, &mut exited, &mut kernel, &mut user) };
    if timed == 0 {
        return None;
    }
    let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: size,
        ..PROCESS_MEMORY_COUNTERS::default()
    };
    let measured = unsafe { K32GetProcessMemoryInfo(process.0, &mut counters, size) };
    if measured == 0 {
        return None;
    }
    let units = hundreds_of_nanos(kernel).saturating_add(hundreds_of_nanos(user));
    Some(Sample {
        cpu_time: Duration::from_nanos(units.saturating_mul(100)),
        rss_bytes: counters.WorkingSetSize as u64,
    })
}
