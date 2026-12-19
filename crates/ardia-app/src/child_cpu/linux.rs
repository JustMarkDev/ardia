use std::collections::HashMap;

use crate::platform::child_counters::collect_descendants;
pub use crate::platform::child_cpu_stub::{gpu_processes, sample, sample_with_footprint};
use crate::system_state::kib_bytes;

const MAX_CHILDREN: usize = 1024;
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

pub fn process_tree_footprint_bytes() -> Option<u64> {
    let me = std::process::id();
    let own_bytes = private_bytes(me)?;
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Some(own_bytes);
    };
    let stats: HashMap<u32, (u32, u64)> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .filter_map(|pid| Some((pid, stat_of(pid)?)))
        .collect();
    Some(tree_footprint(
        me,
        own_bytes,
        &stats,
        private_bytes,
        stat_of,
    ))
}
