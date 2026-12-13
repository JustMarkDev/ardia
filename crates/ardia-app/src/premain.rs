const MAX_PREMAIN_MS: i64 = 10 * 60_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Premain {
    pub wall_ms: i64,
    pub cpu_ms: Option<i64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PremainFields {
    pub premain_ms: Option<i64>,
    pub premain_offcpu_ms: Option<i64>,
}

pub fn fields(sample: Option<Premain>) -> PremainFields {
    let Some(sample) = sample.filter(|s| (0..MAX_PREMAIN_MS).contains(&s.wall_ms)) else {
        return PremainFields::default();
    };
    PremainFields {
        premain_ms: Some(sample.wall_ms),
        premain_offcpu_ms: sample
            .cpu_ms
            .filter(|cpu| *cpu >= 0)
            .map(|cpu| sample.wall_ms.saturating_sub(cpu).max(0)),
    }
}

pub fn elapsed_ms(started_us: i64, now_us: i64) -> Option<i64> {
    (started_us > 0 && now_us >= started_us).then(|| (now_us - started_us) / 1000)
}

pub fn stat_start_ticks(stat: &str) -> Option<u64> {
    let fields = &stat[stat.rfind(')')? + 1..];
    fields.split_whitespace().nth(19)?.parse().ok()
}

pub fn ticks_to_us(ticks: u64, per_second: u64) -> Option<i64> {
    if per_second == 0 {
        return None;
    }
    let us = u128::from(ticks) * 1_000_000 / u128::from(per_second);
    i64::try_from(us).ok()
}

pub const FILETIME_UNIX_EPOCH: i64 = 116_444_736_000_000_000;

pub fn filetime_to_unix_us(filetime: u64) -> Option<i64> {
    let filetime = i64::try_from(filetime).ok()?;
    (filetime > FILETIME_UNIX_EPOCH).then(|| (filetime - FILETIME_UNIX_EPOCH) / 10)
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
fn unix_now_us() -> Option<i64> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    i64::try_from(now.as_micros()).ok()
}

#[cfg(target_os = "macos")]
pub fn process_start_us() -> Option<i64> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let read = unsafe {
        libc::proc_pidinfo(
            libc::getpid(),
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    (read == size && info.pbi_start_tvsec > 0)
        .then(|| info.pbi_start_tvsec as i64 * 1_000_000 + info.pbi_start_tvusec as i64)
}

#[cfg(target_os = "macos")]
pub fn sample(cpu_ms: Option<i64>) -> Option<Premain> {
    let wall_ms = elapsed_ms(process_start_us()?, unix_now_us()?)?;
    Some(Premain { wall_ms, cpu_ms })
}

#[cfg(target_os = "linux")]
fn linux_process_times_us() -> Option<(i64, i64)> {
    let stat = crate::posix::read_lossy("/proc/self/stat")?;
    let per_second = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).ok()?;
    let started_us = ticks_to_us(stat_start_ticks(&stat)?, per_second)?;
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut now) } != 0 {
        return None;
    }
    #[allow(clippy::useless_conversion)]
    let now_us = i64::from(now.tv_sec) * 1_000_000 + i64::from(now.tv_nsec) / 1000;
    Some((started_us, now_us))
}

#[cfg(target_os = "linux")]
pub fn sample(cpu_ms: Option<i64>) -> Option<Premain> {
    let (started_us, now_us) = linux_process_times_us()?;
    let wall_ms = elapsed_ms(started_us, now_us)?;
    Some(Premain { wall_ms, cpu_ms })
}

#[cfg(target_os = "windows")]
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

#[cfg(target_os = "windows")]
pub fn sample(_cpu_ms: Option<i64>) -> Option<Premain> {
    let (started_us, cpu_ms) = windows_process_times()?;
    let wall_ms = elapsed_ms(started_us, unix_now_us()?)?;
    Some(Premain { wall_ms, cpu_ms })
}

#[cfg(any(target_os = "linux", test))]
fn unix_start_us(started_us: i64, boottime_us: i64, unix_us: i64) -> Option<i64> {
    if started_us <= 0 || started_us > boottime_us {
        return None;
    }
    unix_us
        .checked_sub(boottime_us - started_us)
        .filter(|us| *us > 0)
}

#[cfg(target_os = "linux")]
fn process_start_us() -> Option<i64> {
    let (started_us, now_us) = linux_process_times_us()?;
    unix_start_us(started_us, now_us, unix_now_us()?)
}

#[cfg(target_os = "windows")]
fn process_start_us() -> Option<i64> {
    Some(windows_process_times()?.0)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn process_start_us() -> Option<i64> {
    None
}

pub fn process_start_ms() -> Option<i64> {
    process_start_us().map(|us| us / 1000)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub fn sample(_cpu_ms: Option<i64>) -> Option<Premain> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_cpu_time_is_wall_time_less_cpu_time() {
        let split = fields(Some(Premain {
            wall_ms: 2_400,
            cpu_ms: Some(150),
        }));
        assert_eq!(split.premain_ms, Some(2_400));
        assert_eq!(split.premain_offcpu_ms, Some(2_250));
    }

    #[test]
    fn cpu_time_at_or_past_wall_time_leaves_no_off_cpu_time() {
        for cpu_ms in [40, 41, i64::MAX] {
            let split = fields(Some(Premain {
                wall_ms: 40,
                cpu_ms: Some(cpu_ms),
            }));
            assert_eq!(split.premain_ms, Some(40));
            assert_eq!(split.premain_offcpu_ms, Some(0), "cpu {cpu_ms}");
        }
    }

    #[test]
    fn an_unread_or_impossible_sample_sends_neither_field() {
        assert_eq!(fields(None), PremainFields::default());
        for wall_ms in [-1, MAX_PREMAIN_MS, i64::MAX] {
            assert_eq!(
                fields(Some(Premain {
                    wall_ms,
                    cpu_ms: Some(0)
                })),
                PremainFields::default(),
                "wall {wall_ms}"
            );
        }
    }

    #[test]
    fn unknown_or_negative_cpu_time_keeps_the_wall_time_alone() {
        for cpu_ms in [None, Some(-5)] {
            let split = fields(Some(Premain { wall_ms: 0, cpu_ms }));
            assert_eq!(split.premain_ms, Some(0));
            assert_eq!(split.premain_offcpu_ms, None);
        }
    }

    #[test]
    fn a_zero_or_later_start_time_is_no_start_time() {
        assert_eq!(elapsed_ms(0, 5_000_000), None);
        assert_eq!(elapsed_ms(-3, 5_000_000), None);
        assert_eq!(elapsed_ms(6_000_000, 5_000_000), None);
        assert_eq!(elapsed_ms(4_998_500, 5_000_000), Some(1));
        assert_eq!(elapsed_ms(5_000_000, 5_000_000), Some(0));
    }

    #[test]
    fn linux_start_ticks_skip_a_command_name_with_spaces_and_parens() {
        let stat = "4242 (ardia (main) x) S 1 4242 4242 0 -1 4194560 900 0 0 0 7 3 0 0 20 0 12 0 98765 1000 50";
        assert_eq!(stat_start_ticks(stat), Some(98_765));
        assert_eq!(stat_start_ticks("4242 (ardia) S 1 2"), None);
        assert_eq!(stat_start_ticks("no parens at all"), None);
        assert_eq!(ticks_to_us(98_765, 100), Some(987_650_000));
        assert_eq!(ticks_to_us(1, 0), None);
    }

    #[test]
    fn linux_process_age_is_anchored_before_rounding_to_milliseconds() {
        assert_eq!(
            unix_start_us(900_000, 969_800, 1_700_000_000_000_100),
            Some(1_699_999_999_930_300)
        );
        assert_eq!(unix_start_us(0, 100, 1_000), None);
        assert_eq!(unix_start_us(105, 100, 1_000), None);
        assert_eq!(unix_start_us(1, 100, 99), None);
    }

    #[test]
    fn windows_creation_time_counts_from_1601() {
        assert_eq!(filetime_to_unix_us(0), None);
        assert_eq!(filetime_to_unix_us(FILETIME_UNIX_EPOCH as u64), None);
        assert_eq!(
            filetime_to_unix_us(FILETIME_UNIX_EPOCH as u64 + 15_000_000),
            Some(1_500_000)
        );
    }

    #[test]
    fn this_process_reads_a_sane_sample_on_its_platform() {
        let sample = sample(Some(1));
        if cfg!(any(
            target_os = "macos",
            target_os = "linux",
            target_os = "windows"
        )) {
            let sample = sample.expect("a start time on this platform");
            let start = process_start_ms().expect("a Unix process start on this platform");
            let now = ardia_telemetry::ids::now_ms();
            assert!(start > 0 && start <= now && now - start < MAX_PREMAIN_MS * 6);
            assert!(
                (0..MAX_PREMAIN_MS * 6).contains(&sample.wall_ms),
                "{sample:?}"
            );
        } else {
            assert_eq!(sample, None);
        }
    }
}
