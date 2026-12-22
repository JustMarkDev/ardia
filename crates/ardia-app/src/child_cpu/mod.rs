use std::cell::Cell;

use crate::busy_tabs::CpuReading;
use crate::platform::child_cpu as platform;

pub use platform::{gpu_processes, sample};

thread_local! {
    static SHARED_FOOTPRINT: Cell<Option<u64>> = const { Cell::new(None) };
}

#[must_use]
pub struct SharedFootprint(());

impl SharedFootprint {
    fn hold(bytes: Option<u64>) -> Self {
        SHARED_FOOTPRINT.with(|shared| shared.set(bytes));
        Self(())
    }
}

impl Drop for SharedFootprint {
    fn drop(&mut self) {
        SHARED_FOOTPRINT.with(|shared| shared.set(None));
    }
}

pub(crate) fn take_shared_footprint() -> Option<u64> {
    SHARED_FOOTPRINT.with(Cell::take)
}

pub fn sample_and_share_footprint() -> (Option<Vec<CpuReading>>, SharedFootprint) {
    let (readings, footprint) = platform::sample_with_footprint();
    (readings, SharedFootprint::hold(footprint))
}

pub fn process_tree_footprint_bytes() -> Option<u64> {
    take_shared_footprint().or_else(platform::process_tree_footprint_bytes)
}

pub fn is_renderer_command(line: &str) -> bool {
    line.contains(" --type=renderer") && !line.contains(" --extension-process")
}

pub fn is_gpu_command(argv: &[String]) -> bool {
    argv.iter().skip(1).any(|arg| arg == "--type=gpu-process")
}

pub fn argv_of(procargs: &[u8]) -> Option<Vec<String>> {
    let argc_bytes: [u8; 4] = procargs.get(..4)?.try_into().ok()?;
    let argc = usize::try_from(i32::from_ne_bytes(argc_bytes)).ok()?;
    if argc == 0 {
        return None;
    }
    let after_count = &procargs[4..];
    let exec_path_end = after_count.iter().position(|byte| *byte == 0)?;
    let padded = &after_count[exec_path_end..];
    let first_arg = padded.iter().position(|byte| *byte != 0)?;
    let mut rest = &padded[first_arg..];
    let mut argv = Vec::with_capacity(argc.min(256));
    for _ in 0..argc {
        let end = rest.iter().position(|byte| *byte == 0)?;
        argv.push(String::from_utf8_lossy(&rest[..end]).into_owned());
        rest = &rest[end + 1..];
    }
    Some(argv)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::child_counters::{
        ProcessTimes, ProcessTree, bytes_from_memory_counters, collect_descendants, page_readings,
    };

    #[test]
    fn only_page_renderers_are_watched() {
        assert!(is_renderer_command("Helper --type=renderer --lang=en"));
        assert!(!is_renderer_command(
            "Helper --type=renderer --extension-process"
        ));
        assert!(!is_renderer_command("Helper --type=gpu-process"));
    }

    fn argv(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| (*arg).to_owned()).collect()
    }

    fn procargs(argc: i32, exec_path: &str, padding: usize, rest: &[&str]) -> Vec<u8> {
        let mut bytes = argc.to_ne_bytes().to_vec();
        bytes.extend_from_slice(exec_path.as_bytes());
        bytes.extend(std::iter::repeat_n(0u8, padding));
        for part in rest {
            bytes.extend_from_slice(part.as_bytes());
            bytes.push(0);
        }
        bytes
    }

    const HELPER: &str = "/Applications/Ardia.app/Contents/Frameworks/Ardia Helper (GPU).app/Contents/MacOS/Ardia Helper (GPU)";

    #[test]
    fn only_the_gpu_helper_reads_as_the_gpu_process() {
        assert!(is_gpu_command(&argv(&[
            HELPER,
            "--type=gpu-process",
            "--use-gl=disabled",
            "--gpu-recent-crash-count=1"
        ])));
        assert!(!is_gpu_command(&argv(&[HELPER, "--type=renderer"])));
        assert!(!is_gpu_command(&argv(&[HELPER, "--type=gpu-processing"])));
        assert!(!is_gpu_command(&argv(&["--type=gpu-process"])));
    }

    #[test]
    fn procargs_keep_paths_with_spaces_and_drop_the_environment() {
        let bytes = procargs(
            2,
            HELPER,
            3,
            &[
                HELPER,
                "--type=gpu-process",
                "ARDIA_SWITCHES=--use-gl=disabled",
                "HOME=/Users/me",
            ],
        );
        assert_eq!(argv_of(&bytes), Some(argv(&[HELPER, "--type=gpu-process"])));
    }

    #[test]
    fn a_truncated_or_malformed_procargs_reads_as_nothing() {
        let whole = procargs(2, HELPER, 1, &[HELPER, "--type=gpu-process"]);
        assert!(argv_of(&whole).is_some());
        for cut in 0..whole.len() {
            assert_eq!(argv_of(&whole[..cut]), None, "cut at {cut}");
        }
        assert_eq!(argv_of(&procargs(0, HELPER, 1, &[HELPER])), None);
        assert_eq!(argv_of(&procargs(-1, HELPER, 1, &[HELPER])), None);
        assert_eq!(argv_of(&procargs(3, HELPER, 1, &[HELPER, "--a"])), None);
        assert_eq!(argv_of(&[]), None);
    }

    #[test]
    fn a_shared_footprint_answers_one_read_on_its_thread_until_dropped() {
        let shared = SharedFootprint::hold(Some(42));
        let elsewhere = std::thread::spawn(take_shared_footprint)
            .join()
            .expect("other thread");
        assert_eq!(elsewhere, None);
        assert_eq!(process_tree_footprint_bytes(), Some(42));
        assert_ne!(process_tree_footprint_bytes(), Some(42));
        drop(shared);
        let unread = SharedFootprint::hold(Some(7));
        drop(unread);
        assert_eq!(take_shared_footprint(), None);
    }

    const PAGE: &str = "ardia --type=renderer";

    struct Processes(Vec<(u32, u32, u64, Option<&'static str>)>);

    impl ProcessTree for Processes {
        const MAX_DEPTH: u8 = 4;

        fn edges(&self) -> Option<Vec<(u32, u32)>> {
            Some(self.0.iter().map(|p| (p.0, p.1)).collect())
        }

        fn times(&self, pid: u32) -> Option<ProcessTimes> {
            let found = self.0.iter().rfind(|p| p.0 == pid)?;
            Some(ProcessTimes {
                parent: found.1,
                started: found.2,
                cpu_ms: f64::from(pid) * 10.0,
            })
        }

        fn command_line(&self, pid: u32) -> Option<String> {
            let found = self.0.iter().rfind(|p| p.0 == pid)?;
            found.3.map(str::to_owned)
        }
    }

    fn pages_read(processes: Vec<(u32, u32, u64, Option<&'static str>)>) -> Option<Vec<i32>> {
        let readings = page_readings(&Processes(processes), 1)?;
        Some(readings.iter().map(|reading| reading.pid).collect())
    }

    #[test]
    fn pages_are_read_below_the_browser_and_below_its_zygotes() {
        assert_eq!(
            pages_read(vec![
                (1, 0, 100, Some("ardia")),
                (2, 1, 101, Some("ardia --type=zygote")),
                (3, 2, 102, Some("ardia --type=zygote")),
                (4, 3, 103, Some(PAGE)),
                (5, 1, 104, Some(PAGE)),
                (6, 1, 105, Some("ardia --type=renderer --extension-process")),
                (7, 1, 106, Some("ardia --type=gpu-process")),
                (8, 1, 107, None),
                (9, 88, 108, Some(PAGE)),
            ]),
            Some(vec![5, 4])
        );
    }

    #[test]
    fn a_process_that_took_over_an_old_number_is_not_read() {
        assert_eq!(
            pages_read(vec![(1, 0, 100, Some("ardia")), (5, 1, 99, Some(PAGE))]),
            Some(vec![])
        );
        assert_eq!(
            pages_read(vec![
                (1, 0, 100, Some("ardia")),
                (5, 1, 104, Some(PAGE)),
                (5, 77, 200, Some(PAGE)),
            ]),
            Some(vec![])
        );
        assert_eq!(pages_read(vec![(5, 1, 104, Some(PAGE))]), None);
    }

    #[test]
    fn collect_descendants_respects_depth_cap_and_cycles() {
        let edges = [
            (2, 1),
            (3, 1),
            (4, 2),
            (5, 4),
            (6, 5),
            (1, 3),
            (7, 7),
            (0, 1),
            (99, 88),
        ];
        assert_eq!(
            collect_descendants(1, &edges, 3, 1024),
            vec![(2, 1), (3, 1), (4, 2), (5, 4)]
        );
        assert_eq!(collect_descendants(1, &edges, 3, 3), vec![(2, 1), (3, 1)]);
    }

    #[test]
    fn bytes_from_memory_counters_falls_back_to_private_usage_on_older_windows() {
        assert_eq!(bytes_from_memory_counters(112, 112, 4096, 8192), 4096);
        assert_eq!(bytes_from_memory_counters(112, 112, 0, 8192), 0);
        assert_eq!(bytes_from_memory_counters(80, 112, 0, 8192), 8192);
    }
}
