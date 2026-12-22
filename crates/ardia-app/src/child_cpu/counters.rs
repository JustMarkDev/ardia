use std::collections::{HashMap, HashSet, VecDeque};

use crate::busy_tabs::CpuReading;
use crate::child_cpu::is_renderer_command;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ProcessTimes {
    pub parent: u32,
    pub started: u64,
    pub cpu_ms: f64,
}

pub(crate) const MAX_CHILDREN: usize = 1024;

pub(crate) trait ProcessTree {
    const MAX_DEPTH: u8;

    fn edges(&self) -> Option<Vec<(u32, u32)>>;
    fn times(&self, pid: u32) -> Option<ProcessTimes>;
    fn command_line(&self, pid: u32) -> Option<String>;
}

pub(crate) fn page_readings<T: ProcessTree>(tree: &T, root: u32) -> Option<Vec<CpuReading>> {
    let edges = tree.edges()?;
    let mut started = HashMap::from([(root, tree.times(root)?.started)]);
    let mut readings = Vec::new();
    for (pid, parent) in collect_descendants(root, &edges, T::MAX_DEPTH, MAX_CHILDREN) {
        let Some(&parent_started) = started.get(&parent) else {
            continue;
        };
        let Some(first) = tree
            .times(pid)
            .filter(|times| times.parent == parent && times.started >= parent_started)
        else {
            continue;
        };
        started.insert(pid, first.started);
        if !tree
            .command_line(pid)
            .is_some_and(|line| is_renderer_command(&line))
        {
            continue;
        }
        let same = tree
            .times(pid)
            .filter(|times| times.parent == parent && times.started == first.started);
        if let (Some(times), Ok(pid)) = (same, i32::try_from(pid)) {
            readings.push(CpuReading {
                pid,
                started: times.started as f64,
                cpu_ms: times.cpu_ms,
            });
        }
    }
    Some(readings)
}

#[cfg(any(windows, test))]
pub(crate) fn bytes_from_memory_counters(
    returned_cb: usize,
    ex2_size: usize,
    private_working_set: u64,
    private_usage: u64,
) -> u64 {
    if returned_cb >= ex2_size {
        private_working_set
    } else {
        private_usage
    }
}

pub(crate) fn collect_descendants(
    root: u32,
    edges: &[(u32, u32)],
    max_depth: u8,
    max_nodes: usize,
) -> Vec<(u32, u32)> {
    let mut by_parent: HashMap<u32, Vec<u32>> = HashMap::new();
    for &(pid, ppid) in edges {
        if pid != 0 && pid != ppid {
            by_parent.entry(ppid).or_default().push(pid);
        }
    }
    let mut seen = HashSet::new();
    seen.insert(root);
    let mut queue = VecDeque::new();
    queue.push_back((root, 0u8));
    let mut out = Vec::new();
    while let Some((parent, depth)) = queue.pop_front() {
        if depth >= max_depth || seen.len() >= max_nodes {
            continue;
        }
        let Some(children) = by_parent.get(&parent) else {
            continue;
        };
        for &pid in children {
            if seen.len() >= max_nodes || !seen.insert(pid) {
                continue;
            }
            out.push((pid, parent));
            queue.push_back((pid, depth + 1));
        }
    }
    out
}

#[cfg(test)]
pub(crate) fn assert_only_the_page_is_read(
    page: &mut std::process::Command,
    other: &mut std::process::Command,
) {
    use std::process::{Child, Command};
    use std::time::{Duration, Instant};

    struct Running(Child);

    impl Running {
        fn start(command: &mut Command) -> Self {
            Self(command.spawn().expect("a child starts"))
        }

        fn reading(&self) -> Option<CpuReading> {
            crate::child_cpu::sample()
                .expect("this process's children can be read")
                .into_iter()
                .find(|reading| u32::try_from(reading.pid) == Ok(self.0.id()))
        }
    }

    impl Drop for Running {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn eventually(what: &str, read: impl Fn() -> Option<CpuReading>) -> CpuReading {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(reading) = read() {
                return reading;
            }
            assert!(Instant::now() < deadline, "never saw {what}");
            std::thread::yield_now();
        }
    }

    let other = Running::start(other);
    let page = Running::start(page);
    let first = eventually("the page process", || page.reading());
    let later = eventually("its processor time grow", || {
        page.reading().filter(|now| now.cpu_ms > first.cpu_ms)
    });
    assert_eq!(later.started, first.started);
    assert_eq!(other.reading(), None);
}
