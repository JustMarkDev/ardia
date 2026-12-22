use super::*;

const PID: u32 = 700;
const STARTED: i64 = 1_797_900_468_876;

fn report(process: &str, pid: u64, parent: u64, launched: i64) -> Report {
    Report {
        process: process.to_owned(),
        pid: Some(pid),
        parent: Some(parent),
        launched: Some(launched as f64),
        ..Report::default()
    }
}

fn noted(data_dir: &Path, runs: &[(u32, i64)]) -> Runs {
    for (pid, started) in runs {
        note_run(data_dir, *pid, *started);
    }
    Runs::of(data_dir)
}

#[test]
fn a_browser_crash_is_ours_only_with_our_process_id_and_start_time() {
    let dir = tempfile::tempdir().expect("dir");
    let runs = noted(dir.path(), &[(PID, STARTED)]);
    let own = |pid, launched| runs.own(&report("browser", pid, 1, launched));
    assert!(own(700, STARTED));
    assert!(own(700, STARTED + 900));
    assert!(!own(701, STARTED), "another copy's process");
    assert!(!own(700, STARTED + 60_000), "the ID, used again later");
    assert!(!runs.own(&Report {
        launched: None,
        ..report("browser", 700, 1, STARTED)
    }));
}

fn seen(data_dir: &Path, pid: u32, started: i64, at: i64) {
    let at = SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(at as u64);
    note_still_running(data_dir, pid, started, at);
}

#[test]
fn a_helper_crash_is_ours_only_when_a_run_we_know_was_alive_started_it() {
    let dir = tempfile::tempdir().expect("dir");
    noted(dir.path(), &[(PID, STARTED), (900, STARTED + 60_000)]);
    seen(dir.path(), PID, STARTED, STARTED + 90_000);
    seen(dir.path(), 900, STARTED + 60_000, STARTED + 70_000);
    let runs = Runs::of(dir.path());
    let own = |parent, launched| runs.own(&report("renderer", 5_000, parent, launched));
    assert!(own(700, STARTED + 30_000));
    assert!(own(700, STARTED + 90_000), "a second launch ends nothing");
    assert!(own(900, STARTED + 65_000));
    assert!(!own(701, STARTED + 30_000), "another copy's page");
    assert!(!own(700, STARTED - 60_000), "before we started");
    assert!(
        !own(700, STARTED + 86_400_000),
        "a day later the ID belongs to another copy"
    );
}

#[test]
fn a_copied_data_folder_claims_none_of_the_originals_runs() {
    let dir = tempfile::tempdir().expect("dir");
    let (original, copy) = (dir.path().join("original"), dir.path().join("copy"));
    std::fs::create_dir_all(&original).expect("original");
    noted(&original, &[(PID, STARTED)]);
    std::fs::rename(&original, &copy).expect("copy");
    assert_eq!(Runs::of(&copy), Runs::default());
}

#[test]
fn only_the_newest_runs_are_kept_and_a_missing_data_folder_is_never_made() {
    let dir = tempfile::tempdir().expect("dir");
    let many: Vec<(u32, i64)> = (0..80).map(|n| (n, STARTED + i64::from(n))).collect();
    let runs = noted(dir.path(), &many);
    assert_eq!(runs.0.len(), MAX_RUNS);
    assert_eq!(runs.0[0].pid, 16);
    let left = std::fs::read_dir(dir.path().join(RUNS_FOLDER)).expect("runs");
    assert_eq!(left.count(), MAX_RUNS);
    let missing = dir.path().join("missing");
    note_run(&missing, PID, STARTED);
    assert!(!missing.exists());
}
