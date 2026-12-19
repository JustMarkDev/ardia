use std::time::{Duration, Instant};

use crate::plugins::v3::inspector::proc_stats::{Sample, sample};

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
