use std::time::{Duration, UNIX_EPOCH};

use super::*;
use crate::native_crash::minidump::tests::Crash;

fn write(database: &Path, name: &str, bytes: &[u8], at_ms: u64) {
    let path = database.join(name);
    std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
    std::fs::write(&path, bytes).expect("dump");
    std::fs::File::options()
        .write(true)
        .open(&path)
        .and_then(|file| file.set_modified(UNIX_EPOCH + Duration::from_millis(at_ms)))
        .expect("time");
}

fn helper() -> Vec<u8> {
    Crash::of("renderer").bytes()
}

fn times(scan: &Scan) -> Vec<f64> {
    scan.reports.iter().map(|(_, r)| r.file_time).collect()
}

fn scanned(database: &Path, cutoff_ms: i64, after: &Progress) -> Scan {
    read_after(database, cutoff_ms, after, &Tries::new(), &DISK)
}

fn every_scan(database: &Path) -> Vec<Scan> {
    let mut progress = Progress::default();
    let mut scans = Vec::new();
    loop {
        let scan = scanned(database, 0, &progress);
        if scan.progress == progress {
            return scans;
        }
        progress = scan.progress.clone();
        scans.push(scan);
    }
}

#[test]
fn only_new_dumps_are_read_and_the_newest_five_of_each_kind_kept() {
    let dir = tempfile::tempdir().expect("dir");
    for n in 0..8 {
        write(
            dir.path(),
            &format!("pending/{n}.dmp"),
            &helper(),
            2_000 + n,
        );
    }
    let browser = Crash::windows().bytes();
    write(dir.path(), "reports/old.dmp", &browser, 1_000);
    write(dir.path(), "reports/new.dmp", &browser, 3_000);
    write(dir.path(), "reports/new.meta", b"x", 4_000);
    let scan = scanned(dir.path(), 1_000, &Progress::default());
    assert_eq!(
        times(&scan),
        [2_003.0, 2_004.0, 2_005.0, 2_006.0, 2_007.0, 3_000.0]
    );
    assert!(
        scanned(dir.path(), 1_000, &scan.progress)
            .reports
            .is_empty()
    );
    assert!(
        scanned(dir.path(), 3_000, &Progress::default())
            .reports
            .is_empty()
    );
}

#[test]
fn malformed_dumps_and_helper_crashes_never_hide_a_browser_crash() {
    let mut cut = Crash::linux().bytes();
    cut.truncate(200);
    for in_front in [vec![7; 64], cut, helper()] {
        let dir = tempfile::tempdir().expect("dir");
        write(
            dir.path(),
            "pending/browser.dmp",
            &Crash::linux().bytes(),
            1_000,
        );
        for n in 1..=20 {
            write(
                dir.path(),
                &format!("pending/{n}.dmp"),
                &in_front,
                1_000 + n,
            );
        }
        let scan = scanned(dir.path(), 0, &Progress::default());
        let browsers = scan.reports.iter().filter(|(_, r)| r.process == "browser");
        assert_eq!(browsers.count(), 1);
        assert_eq!(scan.progress.written_ms, 1_020);
    }
}

#[test]
fn a_crash_on_either_side_of_a_full_scan_is_sent_exactly_once() {
    let count = MAX_DUMPS as u64;
    for crash_at in [0, count - 1, count, count + 40] {
        let dir = tempfile::tempdir().expect("dir");
        for n in (0..count + 41).filter(|n| *n != crash_at) {
            write(
                dir.path(),
                &format!("pending/{n:04}.dmp"),
                &[7; 8],
                1_000 + n,
            );
        }
        let name = format!("pending/{crash_at:04}.dmp");
        write(dir.path(), &name, &Crash::linux().bytes(), 1_000 + crash_at);
        let scans = every_scan(dir.path());
        assert_eq!(scans.len(), 2);
        let sent: usize = scans.iter().map(|scan| scan.reports.len()).sum();
        assert_eq!(sent, 1, "crash at {crash_at}");
    }
}

#[test]
fn dumps_written_in_the_same_millisecond_survive_a_full_scan() {
    let dir = tempfile::tempdir().expect("dir");
    for n in 0..MAX_DUMPS {
        write(dir.path(), &format!("pending/a{n:04}.dmp"), &[7; 8], 1_000);
    }
    write(dir.path(), "pending/b.dmp", &Crash::linux().bytes(), 1_000);
    let scans = every_scan(dir.path());
    let sent: usize = scans.iter().map(|scan| scan.reports.len()).sum();
    assert_eq!((scans.len(), sent), (2, 1));
}

#[test]
fn remembered_folders_stay_few_and_the_current_one_always_stays() {
    let mut folders = Map::new();
    for n in 0..20 {
        let folder = PathBuf::from(format!("/profile/{n}"));
        let progress = Progress {
            written_ms: 100 - n,
            name: String::new(),
        };
        folders = with_progress(folders, &folder, &progress, &Tries::new());
        assert_eq!(folders[&folder_key(&folder)]["at"], 100 - n);
    }
    assert_eq!(folders.len(), MAX_FOLDERS);
}

fn opening(open: fn(&Path) -> io::Result<Box<dyn Read>>) -> Disk {
    Disk { open, ..DISK }
}

#[test]
fn a_dump_that_cannot_be_read_yet_waits_and_nothing_is_sent_twice() {
    let dir = tempfile::tempdir().expect("dir");
    for (name, at) in [("a", 1_000), ("b", 2_000), ("c", 3_000)] {
        let name = format!("pending/{name}.dmp");
        write(dir.path(), &name, &Crash::linux().bytes(), at);
    }
    let start = Progress::default();
    let locked = opening(|path| {
        if path.ends_with("b.dmp") {
            Err(ErrorKind::PermissionDenied.into())
        } else {
            open_file(path)
        }
    });
    let held = read_after(dir.path(), 0, &start, &Tries::new(), &locked);
    assert_eq!(times(&held), [1_000.0]);
    assert_eq!(held.progress.name, "a.dmp");
    assert_eq!(held.tries, Tries::from([("b.dmp".to_owned(), 1)]));
    let freed = read_after(dir.path(), 0, &held.progress, &held.tries, &DISK);
    assert_eq!(times(&freed), [2_000.0, 3_000.0]);
    assert!(freed.tries.is_empty());
}

#[test]
fn dumps_that_never_become_readable_hold_the_rest_only_a_few_times_each() {
    let dir = tempfile::tempdir().expect("dir");
    for (name, at) in [("one", 1_000), ("two", 2_000), ("ok", 3_000)] {
        let name = format!("pending/{name}.dmp");
        write(dir.path(), &name, &Crash::linux().bytes(), at);
    }
    let stuck = opening(|path| {
        if path.ends_with("ok.dmp") {
            open_file(path)
        } else {
            Err(ErrorKind::PermissionDenied.into())
        }
    });
    let (mut progress, mut tries, mut scans, mut sent) = (Progress::default(), Tries::new(), 0, 0);
    while sent == 0 {
        let scan = read_after(dir.path(), 0, &progress, &tries, &stuck);
        (progress, tries) = (scan.progress, scan.tries);
        sent += scan.reports.len();
        scans += 1;
        assert!(scans <= 2 * MAX_TRIES + 1, "stuck behind {tries:?}");
    }
    assert_eq!((sent, scans), (1, 2 * MAX_TRIES + 1));
}

#[test]
fn a_dump_deleted_before_it_is_read_or_a_missing_folder_holds_nothing() {
    let dir = tempfile::tempdir().expect("dir");
    write(dir.path(), "pending/a.dmp", &Crash::linux().bytes(), 1_000);
    write(dir.path(), "pending/b.dmp", &Crash::linux().bytes(), 2_000);
    let deleted = opening(|path| {
        if path.ends_with("a.dmp") {
            Err(ErrorKind::NotFound.into())
        } else {
            open_file(path)
        }
    });
    let scan = read_after(dir.path(), 0, &Progress::default(), &Tries::new(), &deleted);
    assert_eq!(times(&scan), [2_000.0]);
    assert!(scan.tries.is_empty());
}

#[test]
fn a_folder_that_cannot_be_listed_never_lets_another_folder_pass_its_dumps() {
    let dir = tempfile::tempdir().expect("dir");
    let (linux, windows) = (Crash::linux().bytes(), Crash::windows().bytes());
    write(dir.path(), "pending/new.dmp", &linux, 9_000);
    write(dir.path(), "reports/old.dmp", &windows, 1_000);
    let start = Progress::default();
    let locked = Disk {
        list: |folder| {
            if folder.ends_with("reports") {
                Err(ErrorKind::PermissionDenied.into())
            } else {
                std::fs::read_dir(folder)
            }
        },
        ..DISK
    };
    let held = read_after(dir.path(), 0, &start, &Tries::new(), &locked);
    assert_eq!((held.reports.len(), &held.progress), (0, &start));
    let freed = read_after(dir.path(), 0, &held.progress, &held.tries, &DISK);
    assert_eq!(times(&freed), [1_000.0, 9_000.0]);
}

#[test]
fn an_event_keeps_its_id_when_its_dump_is_read_again() {
    let folder = Path::new("/profile/Crashpad");
    let id = event_id("epoch", folder, 1_000, "a.dmp");
    assert_eq!(id, event_id("epoch", folder, 1_000, "a.dmp"));
    assert!(uuid::Uuid::parse_str(&id).is_ok());
    for other in [
        event_id("later", folder, 1_000, "a.dmp"),
        event_id("epoch", Path::new("/other"), 1_000, "a.dmp"),
        event_id("epoch", folder, 1_000, "b.dmp"),
    ] {
        assert_ne!(id, other);
    }
}

#[test]
fn a_crash_a_full_queue_refused_is_sent_by_the_next_scan_and_none_twice() {
    let dir = tempfile::tempdir().expect("dir");
    for n in 1..=4 {
        let name = format!("pending/{n}.dmp");
        write(dir.path(), &name, &Crash::linux().bytes(), n * 1_000);
    }
    crate::client::tests::with_a_stopped_worker(|client, fill_all_but, sent| {
        let consent = crate::consent_now();
        let report = || report_new_dumps(client, dir.path(), consent.as_ref(), &|_| Map::new());
        fill_all_but(2);
        let first = report();
        assert!((1..4).contains(&first), "{first}");
        let disk = std::fs::read_to_string(client.data_dir().join("telemetry.json"));
        assert!(
            !disk.expect("saved").contains(PROGRESS_FIELD),
            "progress reached the disk before the queued crash did"
        );
        let mut ids = sent();
        assert_eq!(report(), 4 - first);
        ids.extend(sent());
        assert_eq!(ids.len(), 4);
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 4, "a crash was sent twice");
        assert_eq!(report(), 0);
    });
}

#[test]
fn dumps_from_before_the_engine_kept_them_apart_are_never_read() {
    let dir = tempfile::tempdir().expect("dir");
    let (one, two) = (dir.path().join("one"), dir.path().join("two"));
    let dump = |database: &Path, name: &str| {
        let folder = database.join("reports");
        std::fs::create_dir_all(&folder).expect("folder");
        std::thread::sleep(Duration::from_millis(5));
        std::fs::write(folder.join(name), Crash::windows().bytes()).expect("dump");
        std::thread::sleep(Duration::from_millis(5));
    };
    crate::client::tests::with_a_stopped_worker(|client, _, _| {
        let consent = crate::consent_now();
        let launch = |database: &Path| {
            trust_dumps_from_now_on(client, Some(database));
            report_new_dumps(client, database, consent.as_ref(), &|_| Map::new())
        };
        assert_eq!(
            client.saved_number("crashCursor"),
            Some(1),
            "sharing cuts nothing"
        );
        dump(&one, "before.dmp");
        assert_eq!(launch(&one), 0);
        dump(&one, "after.dmp");
        dump(&two, "before.dmp");
        assert_eq!(launch(&one), 1);
        assert_eq!(launch(&two), 0, "each profile has its own moment");
        trust_dumps_from_now_on(client, None);
        dump(&one, "older engine again.dmp");
        assert_eq!(launch(&one), 0);
        dump(&one, "after that.dmp");
        assert_eq!(launch(&one), 1);
    });
}
