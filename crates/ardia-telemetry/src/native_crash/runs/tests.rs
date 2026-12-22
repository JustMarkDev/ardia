use super::*;

#[cfg_attr(not(windows), path = "tests/links.rs")]
#[cfg_attr(windows, path = "tests/windows.rs")]
mod links;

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
        note_run(data_dir, *pid, *started, &Ran::default());
    }
    Runs::of(data_dir)
}

#[test]
fn a_browser_crash_is_ours_only_with_our_process_id_and_start_time() {
    let dir = tempfile::tempdir().expect("dir");
    let runs = noted(dir.path(), &[(PID, STARTED)]);
    let own = |pid, launched| {
        runs.that_crashed(&report("browser", pid, 1, launched))
            .is_some()
    };
    assert!(own(700, STARTED));
    assert!(own(700, STARTED + 900));
    assert!(!own(701, STARTED), "another copy's process");
    assert!(!own(700, STARTED + 60_000), "the ID, used again later");
    let undated = Report {
        launched: None,
        ..report("browser", 700, 1, STARTED)
    };
    assert_eq!(runs.that_crashed(&undated), None);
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
    let own = |parent, launched| {
        runs.that_crashed(&report("renderer", 5_000, parent, launched))
            .is_some()
    };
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
    note_run(&missing, PID, STARTED, &Ran::default());
    assert!(!missing.exists());
}

#[test]
fn a_run_remembers_what_it_was_and_anything_else_in_its_note_is_ignored() {
    let dir = tempfile::tempdir().expect("dir");
    let ran = Ran {
        version: Some("0.3.0-nightly.1".into()),
        build: Some("101".into()),
    };
    note_run(dir.path(), PID, STARTED, &ran);
    seen(dir.path(), PID, STARTED, STARTED + 90_000);
    let later = Ran {
        version: Some("0.3.0-nightly.2".into()),
        build: None,
    };
    note_run(dir.path(), PID, STARTED, &later);
    let crashed = |runs: &Runs| {
        runs.that_crashed(&report("browser", 700, 1, STARTED))
            .cloned()
    };
    assert_eq!(crashed(&Runs::of(dir.path())), Some(ran));
    let note = note_of(dir.path(), PID, STARTED);
    let long = "9".repeat(10_000);
    for text in ["", "\n", "secret\n/home/me\n", "\u{0}\u{1}", long.as_str()] {
        std::fs::write(&note, text).expect("note");
        assert_eq!(crashed(&Runs::of(dir.path())), Some(Ran::default()));
    }
    std::fs::write(&note, [0xff, 0xfe, 0x00]).expect("note");
    assert_eq!(crashed(&Runs::of(dir.path())), Some(Ran::default()));
}

#[test]
fn a_note_that_is_a_link_is_never_read() {
    let dir = tempfile::tempdir().expect("dir");
    note_run(dir.path(), PID, STARTED, &Ran::default());
    let (note, other) = (note_of(dir.path(), PID, STARTED), dir.path().join("other"));
    std::fs::write(&other, "0.3.0\n101\n").expect("other");
    std::fs::remove_file(&note).expect("note");
    if !links::link(&other, &note) {
        return;
    }
    assert_eq!(Ran::from_note(&note), Ran::default());
    assert_eq!(Ran::from_note(&other).version.as_deref(), Some("0.3.0"));
}
