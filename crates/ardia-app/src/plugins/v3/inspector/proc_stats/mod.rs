use std::collections::HashMap;
use std::time::{Duration, Instant};

#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod platform;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sample {
    pub cpu_time: Duration,
    pub rss_bytes: u64,
}

pub fn sample(pid: u32) -> Option<Sample> {
    if pid == 0 {
        return None;
    }
    platform::sample(pid)
}

#[derive(Default)]
pub struct CpuMeter {
    seen: HashMap<u32, (Instant, Duration)>,
}

fn cpu_ceiling() -> f32 {
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    100.0 * cores as f32
}

impl CpuMeter {
    pub fn percent(&mut self, pid: u32, sample: Sample, now: Instant) -> Option<f32> {
        let previous = self.seen.insert(pid, (now, sample.cpu_time))?;
        let (then, cpu_then) = previous;
        let wall = now.saturating_duration_since(then);
        if wall.is_zero() {
            return Some(0.0);
        }
        let cpu = sample.cpu_time.saturating_sub(cpu_then);
        let percent = 100.0 * cpu.as_secs_f64() / wall.as_secs_f64();
        if !percent.is_finite() {
            return Some(0.0);
        }
        Some((percent as f32).clamp(0.0, cpu_ceiling()))
    }

    pub fn forget_except(&mut self, live: &[u32]) {
        self.seen.retain(|pid, _| live.contains(pid));
    }
}

pub fn parse_linux_stat(text: &str) -> Option<(u64, u64)> {
    let close = text.rfind(')')?;
    let mut fields = text.get(close + 1..)?.split_whitespace();
    let utime = fields.nth(11)?.parse().ok()?;
    let stime = fields.next()?.parse().ok()?;
    Some((utime, stime))
}

pub fn parse_linux_statm(text: &str) -> Option<u64> {
    text.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::{
        CpuMeter, Duration, Instant, Sample, cpu_ceiling, parse_linux_stat, parse_linux_statm,
        sample,
    };

    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    #[test]
    fn the_current_process_reports_memory_and_growing_cpu_time() {
        fn spin_until_cpu_grows(pid: u32, from: Duration) -> Option<Sample> {
            let deadline = Instant::now() + Duration::from_millis(2000);
            let mut work: u64 = 0;
            while Instant::now() < deadline {
                let burst = Instant::now() + Duration::from_millis(20);
                while Instant::now() < burst {
                    work = std::hint::black_box(work.wrapping_mul(31).wrapping_add(7));
                }
                let now = sample(pid)?;
                if now.cpu_time > from {
                    return Some(now);
                }
            }
            None
        }

        let pid = std::process::id();
        let first = sample(pid).expect("the current process can be sampled");
        assert!(first.rss_bytes > 0, "{first:?}");
        let later = spin_until_cpu_grows(pid, first.cpu_time).expect("cpu time grows under work");
        assert!(later.cpu_time > first.cpu_time);
        assert!(later.rss_bytes > 0);
    }

    #[test]
    fn pid_zero_and_an_unused_pid_have_no_sample() {
        assert_eq!(sample(0), None);
        assert_eq!(sample(u32::MAX - 7), None);
    }

    fn at(cpu_ms: u64) -> Sample {
        Sample {
            cpu_time: Duration::from_millis(cpu_ms),
            rss_bytes: 1,
        }
    }

    #[test]
    fn the_meter_needs_two_samples_then_reports_the_share_of_wall_time() {
        let start = Instant::now();
        let mut meter = CpuMeter::default();
        assert_eq!(meter.percent(7, at(10), start), None);
        let half = meter
            .percent(7, at(60), start + Duration::from_millis(100))
            .expect("second sample");
        assert!((half - 50.0).abs() < 0.01, "{half}");
        assert_eq!(
            meter.percent(7, at(60), start + Duration::from_millis(100)),
            Some(0.0),
            "no wall time passed"
        );
        assert_eq!(
            meter.percent(7, at(20), start + Duration::from_millis(200)),
            Some(0.0),
            "a cpu counter that went backwards reads as idle"
        );
        let huge = meter
            .percent(7, at(1_000_000), start + Duration::from_millis(300))
            .expect("third sample");
        assert_eq!(huge, cpu_ceiling(), "clamped to every core busy");
    }

    #[test]
    fn forgetting_drops_dead_pids_so_they_start_over() {
        let start = Instant::now();
        let mut meter = CpuMeter::default();
        assert_eq!(meter.percent(1, at(0), start), None);
        assert_eq!(meter.percent(2, at(0), start), None);
        meter.forget_except(&[2]);
        let later = start + Duration::from_millis(50);
        assert_eq!(meter.percent(1, at(10), later), None);
        assert!(meter.percent(2, at(10), later).is_some());
    }

    #[test]
    fn linux_stat_lines_parse_past_an_odd_command_name() {
        let line = "4242 (my (odd) proc) S 1 4242 4242 0 -1 4194560 120 0 0 0 731 289 0 0 20 0 3 0 9000 1000 50 18446744073709551615";
        assert_eq!(parse_linux_stat(line), Some((731, 289)));
        assert_eq!(
            parse_linux_stat("1 (init) S 0 1 1 0 -1 0 0 0 0 0 5 9\n"),
            Some((5, 9))
        );
        assert_eq!(parse_linux_stat("1 (init) S 0 1"), None);
        assert_eq!(parse_linux_stat("no parenthesis here"), None);
        assert_eq!(parse_linux_stat("1 (x) S 0 1 1 0 -1 0 0 0 0 0 a b"), None);
    }

    #[test]
    fn linux_statm_reads_resident_pages() {
        assert_eq!(parse_linux_statm("2048 512 128 4 0 300 0\n"), Some(512));
        assert_eq!(parse_linux_statm("2048"), None);
        assert_eq!(parse_linux_statm(""), None);
    }
}
