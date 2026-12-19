#[path = "now.rs"]
mod now;
use now::unix_now_us;

use crate::premain::{Premain, elapsed_ms, filetime_to_unix_us};

fn windows_process_times() -> Option<(i64, Option<i64>)> {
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
    let cpu_ms = i64::try_from(ticks(kernel).saturating_add(ticks(user)) / 10_000).ok();
    Some((filetime_to_unix_us(ticks(created))?, cpu_ms))
}

pub fn sample(_cpu_ms: Option<i64>) -> Option<Premain> {
    let (started_us, cpu_ms) = windows_process_times()?;
    let wall_ms = elapsed_ms(started_us, unix_now_us()?)?;
    Some(Premain { wall_ms, cpu_ms })
}

pub(crate) fn process_start_us() -> Option<i64> {
    Some(windows_process_times()?.0)
}
