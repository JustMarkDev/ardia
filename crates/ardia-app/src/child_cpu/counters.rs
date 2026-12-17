use std::collections::{HashMap, HashSet, VecDeque};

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
