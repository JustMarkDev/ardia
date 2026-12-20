#[path = "now.rs"]
mod now;
use now::unix_now_us;

use crate::premain::{Premain, elapsed_ms, filetime_to_unix_us};

struct ProcessTimes {
    created: u64,
    cpu_100ns: u64,
}

fn windows_process_times() -> Option<ProcessTimes> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let empty = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (empty, empty, empty, empty);
    let read = unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    } != 0;
    if !read {
        return None;
    }
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    Some(ProcessTimes {
        created: ticks(created),
        cpu_100ns: ticks(kernel).saturating_add(ticks(user)),
    })
}

pub(crate) fn process_cpu_us() -> Option<u64> {
    Some(windows_process_times()?.cpu_100ns / 10)
}

pub fn sample(_cpu_ms: Option<i64>) -> Option<Premain> {
    let times = windows_process_times()?;
    let started_us = filetime_to_unix_us(times.created)?;
    let cpu_ms = i64::try_from(times.cpu_100ns / 10_000).ok();
    let wall_ms = elapsed_ms(started_us, unix_now_us()?)?;
    Some(Premain { wall_ms, cpu_ms })
}

pub(crate) fn process_start_us() -> Option<i64> {
    filetime_to_unix_us(windows_process_times()?.created)
}
