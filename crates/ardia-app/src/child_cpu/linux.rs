use std::collections::HashMap;

use crate::busy_tabs::CpuReading;
use crate::platform::child_counters::{
    MAX_CHILDREN, ProcessTimes, ProcessTree, collect_descendants, page_readings,
};
pub use crate::platform::child_cpu_stub::gpu_processes;
use crate::plugins::v3::inspector::proc_stats::parse_linux_stat;
use crate::system_state::kib_bytes;

const MAX_DEPTH: u8 = 4;

pub(super) fn parent_and_start(stat: &str) -> Option<(u32, u64)> {
    let ppid = stat
        .get(stat.rfind(')')? + 1..)?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()?;
    Some((ppid, crate::control_peer::start_time_in_stat(stat)?))
}

pub(super) fn private_bytes_in_smaps_rollup(text: &str) -> Option<u64> {
    kib_bytes(text, "Private_Clean")?.checked_add(kib_bytes(text, "Private_Dirty")?)
}

fn stat_of(pid: u32) -> Option<(u32, u64)> {
    parent_and_start(&crate::posix::read_lossy(format!("/proc/{pid}/stat"))?)
}

fn private_bytes(pid: u32) -> Option<u64> {
    crate::posix::read_lossy(format!("/proc/{pid}/smaps_rollup"))
        .and_then(|text| private_bytes_in_smaps_rollup(&text))
        .or_else(|| {
            kib_bytes(
                &crate::posix::read_lossy(format!("/proc/{pid}/status"))?,
                "RssAnon",
            )
        })
}

pub(super) fn tree_footprint(
    me: u32,
    own_bytes: u64,
    stats: &HashMap<u32, (u32, u64)>,
    bytes_of: impl Fn(u32) -> Option<u64>,
    stat_now: impl Fn(u32) -> Option<(u32, u64)>,
) -> u64 {
    let Some(&(_, me_started)) = stats.get(&me) else {
        return own_bytes;
    };
    let edges: Vec<(u32, u32)> = stats.iter().map(|(&pid, &(ppid, _))| (pid, ppid)).collect();
    let mut verified = HashMap::from([(me, me_started)]);
    let mut total = own_bytes;
    for (pid, ppid) in collect_descendants(me, &edges, MAX_DEPTH, MAX_CHILDREN) {
        let (Some(&parent_started), Some(&(_, started))) = (verified.get(&ppid), stats.get(&pid))
        else {
            continue;
        };
        if started < parent_started {
            continue;
        }
        let Some(bytes) = bytes_of(pid) else {
            continue;
        };
        if stat_now(pid) != Some((ppid, started)) {
            continue;
        }
        total = total.saturating_add(bytes);
        verified.insert(pid, started);
    }
    total
}

fn every_stat() -> Option<HashMap<u32, (u32, u64)>> {
    let entries = std::fs::read_dir("/proc").ok()?;
    Some(
        entries
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
            .filter_map(|pid| Some((pid, stat_of(pid)?)))
            .collect(),
    )
}

pub(super) fn times_in_stat(stat: &str, ticks_per_second: f64) -> Option<ProcessTimes> {
    let (parent, started) = parent_and_start(stat)?;
    let (user, system) = parse_linux_stat(stat)?;
    Some(ProcessTimes {
        parent,
        started,
        cpu_ms: user.saturating_add(system) as f64 * 1_000.0 / ticks_per_second,
    })
}

pub(super) fn line_of_cmdline(cmdline: &str) -> String {
    cmdline.trim_end_matches('\0').replace('\0', " ")
}

struct Proc {
    ticks_per_second: f64,
}

impl Proc {
    fn open() -> Option<Self> {
        let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        (ticks > 0).then_some(Self {
            ticks_per_second: ticks as f64,
        })
    }
}

impl ProcessTree for Proc {
    const MAX_DEPTH: u8 = MAX_DEPTH;

    fn edges(&self) -> Option<Vec<(u32, u32)>> {
        let stats = every_stat()?;
        Some(stats.iter().map(|(&pid, &(ppid, _))| (pid, ppid)).collect())
    }

    fn times(&self, pid: u32) -> Option<ProcessTimes> {
        let stat = crate::posix::read_lossy(format!("/proc/{pid}/stat"))?;
        times_in_stat(&stat, self.ticks_per_second)
    }

    fn command_line(&self, pid: u32) -> Option<String> {
        crate::posix::read_lossy(format!("/proc/{pid}/cmdline")).map(|text| line_of_cmdline(&text))
    }
}

pub fn sample() -> Option<Vec<CpuReading>> {
    page_readings(&Proc::open()?, std::process::id())
}

pub fn sample_with_footprint() -> (Option<Vec<CpuReading>>, Option<u64>) {
    (sample(), None)
}

pub fn process_tree_footprint_bytes() -> Option<u64> {
    let me = std::process::id();
    let own_bytes = private_bytes(me)?;
    let Some(stats) = every_stat() else {
        return Some(own_bytes);
    };
    Some(tree_footprint(
        me,
        own_bytes,
        &stats,
        private_bytes,
        stat_of,
    ))
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::{line_of_cmdline, times_in_stat};
    use crate::child_cpu::is_renderer_command;
    use crate::platform::child_counters::{ProcessTimes, assert_only_the_page_is_read};

    fn endless_loop(args: &[&str]) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", "while :; do :; done", "sh"]).args(args);
        command
    }

    #[test]
    fn a_busy_page_process_is_read_and_another_child_is_not() {
        assert_only_the_page_is_read(
            &mut endless_loop(&["--type=renderer"]),
            &mut endless_loop(&[]),
        );
    }

    #[test]
    fn a_stat_line_gives_the_parent_the_start_and_the_time_used() {
        let stat = "42 (Web (a) b) R 7 1 1 0 -1 0 0 0 0 0 250 50 0 0 20 0 9 0 98765 1 2";
        assert_eq!(
            times_in_stat(stat, 100.0),
            Some(ProcessTimes {
                parent: 7,
                started: 98_765,
                cpu_ms: 3_000.0
            })
        );
        assert_eq!(times_in_stat("42 (ardia) R 7 1", 100.0), None);
    }

    #[test]
    fn a_page_is_known_by_its_own_command_line_or_the_one_chromium_writes_over_it() {
        for cmdline in [
            "/opt/ardia/ardia\0--type=renderer\0--lang=en\0",
            "/opt/ardia/ardia --type=renderer --lang=en\0\0\0",
        ] {
            assert!(is_renderer_command(&line_of_cmdline(cmdline)), "{cmdline}");
        }
        assert!(!is_renderer_command(&line_of_cmdline(
            "/opt/ardia/ardia\0--type=zygote\0"
        )));
    }
}
