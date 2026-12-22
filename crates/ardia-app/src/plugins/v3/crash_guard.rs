use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::grants::GRANTS_FOLDER;

pub const FILE: &str = "crash-guard.json";
pub const HEALTHY_AFTER: Duration = Duration::from_secs(15);
pub const RAPID_CRASHES: usize = 2;
pub const STALE_AFTER: Duration = Duration::from_secs(10 * 60);
pub const MAX_MARKER_BYTES: u64 = 16 * 1024;
pub const MAX_LAUNCHES: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Launch {
    pub started_ms: u64,
    pub plugins: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Marker {
    pub launches: Vec<Launch>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Normal,
    SafeMode { crashes: usize },
}

pub fn path(data_dir: &Path) -> PathBuf {
    data_dir.join(GRANTS_FOLDER).join(FILE)
}

pub fn read(path: &Path) -> Marker {
    crate::plugins::folders::read_regular_capped(path, MAX_MARKER_BYTES)
        .ok()
        .and_then(|text| serde_json::from_str::<Marker>(&text).ok())
        .unwrap_or_default()
}

fn write(path: &Path, marker: &Marker) -> Result<(), String> {
    let text = serde_json::to_vec(marker).map_err(|error| error.to_string())?;
    super::staging::write_atomic(path, &text).map_err(|error| error.to_string())
}

pub fn verdict(unclean: &[Launch], now_ms: u64) -> Verdict {
    let stale = STALE_AFTER.as_millis() as u64;
    let crashes = unclean
        .iter()
        .filter(|launch| launch.plugins)
        .filter(|launch| launch.started_ms <= now_ms && now_ms - launch.started_ms <= stale)
        .count();
    if crashes >= RAPID_CRASHES {
        Verdict::SafeMode { crashes }
    } else {
        Verdict::Normal
    }
}

#[derive(Debug)]
pub struct UnsavedLaunch {
    path: PathBuf,
    marker: Marker,
    started_ms: u64,
}

impl UnsavedLaunch {
    pub fn save(&self) {
        if let Err(problem) = write(&self.path, &self.marker) {
            log::warn!(target: "ardia_app::plugins::v3", "couldn't save the crash guard: {problem}");
        }
    }

    pub fn mark_healthy(&self) -> bool {
        mark_healthy(&self.path, self.started_ms)
    }
}

#[cfg(test)]
pub fn note_launch(path: &Path, now_ms: u64, plugins: bool) -> Verdict {
    let (verdict, launch) = decide_launch(path, now_ms, |_| plugins);
    launch.save();
    verdict
}

pub fn decide_launch(
    path: &Path,
    now_ms: u64,
    permits_plugins: impl FnOnce(Verdict) -> bool,
) -> (Verdict, UnsavedLaunch) {
    let mut marker = read(path);
    let verdict = verdict(&marker.launches, now_ms);
    if verdict != Verdict::Normal {
        marker.launches.clear();
    }
    let plugins = permits_plugins(verdict);
    marker.launches.push(Launch {
        started_ms: now_ms,
        plugins,
    });
    let keep = marker.launches.len().saturating_sub(MAX_LAUNCHES);
    marker.launches.drain(..keep);
    let launch = UnsavedLaunch {
        path: path.to_owned(),
        marker,
        started_ms: now_ms,
    };
    (verdict, launch)
}

pub fn mark_healthy(path: &Path, started_ms: u64) -> bool {
    let mut marker = read(path);
    let before = marker.launches.len();
    marker
        .launches
        .retain(|launch| launch.started_ms > started_ms);
    if marker.launches.len() == before {
        return false;
    }
    if marker.launches.is_empty() {
        return std::fs::remove_file(path).is_ok();
    }
    write(path, &marker).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: u64 = 1000;

    fn launch(started_ms: u64) -> Launch {
        Launch {
            started_ms,
            plugins: true,
        }
    }

    #[test]
    fn two_unclean_launches_with_plugins_turn_on_safe_mode() {
        let now = 1_800_000_000_000;
        assert_eq!(verdict(&[], now), Verdict::Normal);
        assert_eq!(verdict(&[launch(now - 4 * SECOND)], now), Verdict::Normal);
        assert_eq!(
            verdict(&[launch(now - 9 * SECOND), launch(now - 4 * SECOND)], now),
            Verdict::SafeMode { crashes: 2 }
        );
    }

    #[test]
    fn crashes_without_plugins_or_long_ago_never_count() {
        let now = 1_800_000_000_000;
        let quiet = Launch {
            started_ms: now - 2 * SECOND,
            plugins: false,
        };
        assert_eq!(verdict(&[quiet, quiet], now), Verdict::Normal);
        let old = now - STALE_AFTER.as_millis() as u64 - SECOND;
        assert_eq!(
            verdict(&[launch(old), launch(now - SECOND)], now),
            Verdict::Normal
        );
        assert_eq!(
            verdict(&[launch(now + SECOND), launch(now - SECOND)], now),
            Verdict::Normal
        );
    }

    #[test]
    fn a_crash_loop_on_disk_boots_into_safe_mode_and_a_healthy_run_clears_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = path(dir.path());
        let start = 1_800_000_000_000;
        assert_eq!(note_launch(&file, start, true), Verdict::Normal);
        assert_eq!(
            note_launch(&file, start + 3 * SECOND, true),
            Verdict::Normal
        );
        assert_eq!(
            note_launch(&file, start + 6 * SECOND, true),
            Verdict::SafeMode { crashes: 2 }
        );
        assert_eq!(read(&file).launches, vec![launch(start + 6 * SECOND)]);
        assert!(mark_healthy(&file, start + 6 * SECOND));
        assert!(!file.exists());
        assert_eq!(
            note_launch(&file, start + 30 * SECOND, true),
            Verdict::Normal
        );
        assert!(mark_healthy(&file, start + 30 * SECOND));
        assert_eq!(
            note_launch(&file, start + 40 * SECOND, true),
            Verdict::Normal
        );
    }

    #[test]
    fn deciding_leaves_the_disk_alone_until_the_launch_is_saved() {
        let dir = tempfile::tempdir().unwrap();
        let file = path(dir.path());
        let (verdict, unsaved) = decide_launch(&file, 5_000, |_| true);
        assert_eq!(verdict, Verdict::Normal);
        assert!(!file.exists());
        unsaved.save();
        assert_eq!(read(&file).launches, vec![launch(5_000)]);
        assert!(unsaved.mark_healthy());
        assert!(!file.exists());
    }

    #[test]
    fn healthy_marks_only_clear_launches_up_to_their_own() {
        let dir = tempfile::tempdir().unwrap();
        let file = path(dir.path());
        note_launch(&file, 1_000, false);
        note_launch(&file, 2_000, false);
        assert!(mark_healthy(&file, 1_000));
        assert_eq!(read(&file).launches.len(), 1);
        assert!(!mark_healthy(&file, 500));
    }

    #[test]
    fn a_garbled_or_oversized_marker_reads_as_empty_and_the_list_stays_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let file = path(dir.path());
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"{not json").unwrap();
        assert_eq!(read(&file), Marker::default());
        for at in 0..(MAX_LAUNCHES as u64 * 2) {
            note_launch(&file, at, false);
        }
        assert_eq!(read(&file).launches.len(), MAX_LAUNCHES);
    }
}
