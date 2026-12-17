#[cfg(target_os = "macos")]
#[path = "child_cpu/macos.rs"]
mod platform;
#[cfg(not(target_os = "macos"))]
#[path = "child_cpu/fallback.rs"]
mod platform;

use std::cell::Cell;

use crate::busy_tabs::CpuReading;
pub use platform::{gpu_processes, sample};

#[cfg(any(windows, target_os = "linux", test))]
mod counters;
#[cfg(any(windows, test))]
pub(crate) use counters::bytes_from_memory_counters;
#[cfg(any(windows, target_os = "linux", test))]
pub(crate) use counters::collect_descendants;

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

fn take_shared_footprint() -> Option<u64> {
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

    #[cfg(target_os = "macos")]
    #[test]
    fn sampling_this_process_works_without_children() {
        assert!(sample().is_some());
        assert!(gpu_processes().is_empty());
        assert!(process_tree_footprint_bytes().is_some_and(|bytes| bytes > 0));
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

    #[cfg(target_os = "macos")]
    #[test]
    fn one_shared_pass_reads_the_same_tree_as_the_separate_probes() {
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("5")
            .spawn()
            .expect("spawn child");
        let separate_rows = sample().expect("separate sample");
        let separate_bytes = process_tree_footprint_bytes().expect("separate footprint");
        let (rows, shared) = sample_and_share_footprint();
        let shared_bytes = process_tree_footprint_bytes().expect("shared footprint");
        drop(shared);
        let again = sample().expect("sample after the shared pass");
        let _ = child.kill();
        let _ = child.wait();
        let pid = child.id() as i32;
        let rows = rows.expect("shared sample");
        assert!(rows.iter().all(|row| row.pid != pid));
        assert!(again.iter().all(|row| row.pid != pid));
        assert_eq!(rows.len(), separate_rows.len());
        assert!(shared_bytes > 0);
        let drift = shared_bytes.abs_diff(separate_bytes);
        assert!(
            drift < separate_bytes / 2,
            "shared {shared_bytes} vs separate {separate_bytes}"
        );
        assert_eq!(take_shared_footprint(), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn sampling_caches_child_classification_across_ticks() {
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("5")
            .spawn()
            .expect("spawn child");
        let first = sample().expect("first sample");
        let second = sample().expect("second sample");
        let _ = child.kill();
        let _ = child.wait();
        let pid = child.id() as i32;
        assert!(first.iter().all(|row| row.pid != pid));
        assert!(second.iter().all(|row| row.pid != pid));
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

    #[cfg(windows)]
    #[test]
    fn windows_process_tree_footprint_includes_this_process() {
        assert!(process_tree_footprint_bytes().is_some_and(|bytes| bytes > 0));
    }
}
