use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use super::model::{Chance, Disk, Op, OrderViolation, Saves, Violation};
use super::plan::{self, Step};
use super::writer::Writer;
use super::*;

const ROUNDS: u8 = 3;
const CHOICES: u32 = 4;

struct Bits {
    mask: u32,
    used: u32,
}

impl Chance for Bits {
    fn pick(&mut self) -> bool {
        let bit = self.mask >> self.used & 1 == 1;
        self.used += 1;
        bit
    }
}

fn walk(
    disk: Disk,
    plan: &[Step],
    keeps_backup: bool,
    version: u8,
    seen: &mut usize,
) -> Result<(), (u8, usize, u32, Violation)> {
    if version > ROUNDS {
        return Ok(());
    }
    for steps in 0..=plan.len() + 1 {
        let mut written = disk;
        written.write(plan, version, steps.min(plan.len()));
        if steps > plan.len() {
            *seen += 1;
            written
                .check(keeps_backup)
                .map_err(|why| (version, steps, 0, why))?;
            walk(written, plan, keeps_backup, version + 1, seen)?;
            continue;
        }
        for mask in 0..1u32 << CHOICES {
            let mut crashed = written;
            let mut bits = Bits { mask, used: 0 };
            crashed.crash(&mut bits);
            assert!(bits.used <= CHOICES, "a crash took {} choices", bits.used);
            if mask >> bits.used != 0 {
                continue;
            }
            *seen += 1;
            crashed
                .check(keeps_backup)
                .map_err(|why| (version, steps, mask, why))?;
            walk(crashed, plan, keeps_backup, version + 1, seen)?;
        }
    }
    Ok(())
}

fn explore(plan: &[Step], keeps_backup: bool) -> Result<usize, (u8, usize, u32, Violation)> {
    let mut seen = 0;
    walk(Disk::default(), plan, keeps_backup, 1, &mut seen).map(|()| seen)
}

#[test]
fn every_crash_point_and_fate_keeps_the_newest_or_previous_snapshot() {
    let seen = explore(plan::KEEPING_BACKUP, true).expect("no reachable state loses data");
    assert!(seen > 1_000, "the walk covered {seen} states");
    let seen = explore(plan::PLAIN, false).expect("no reachable state loses data");
    assert!(seen > 100, "the walk covered {seen} states");
}

#[test]
fn the_walk_rejects_every_plan_that_could_lose_a_snapshot() {
    use Step::*;
    let broken: [(&[Step], bool, Violation); 6] = [
        (
            &[StageNew, PublishNew, SyncFolder],
            false,
            Violation::LostNewest,
        ),
        (
            &[StageNew, PublishNew, SyncNew, SyncFolder],
            false,
            Violation::LostNewest,
        ),
        (
            &[StageNew, SyncNew, PublishNew],
            false,
            Violation::LostNewest,
        ),
        (
            &[StageNew, SyncNew, PublishNew, SyncFolder],
            true,
            Violation::LostPrevious,
        ),
        (
            &[StageNew, SyncNew, StageBackup, PublishNew, SyncFolder],
            true,
            Violation::LostPrevious,
        ),
        (
            &[
                StageNew,
                SyncNew,
                StageBackup,
                PublishNew,
                SyncFolder,
                PublishBackup,
            ],
            true,
            Violation::LostPrevious,
        ),
    ];
    for (plan, keeps_backup, expected) in broken {
        let found = explore(plan, keeps_backup).expect_err(&format!("{plan:?} must fail"));
        assert_eq!(found.3, expected, "{plan:?}: {found:?}");
    }
}

fn walk_saves(saves: Saves, depth: usize, seen: &mut usize) -> Result<(), OrderViolation> {
    *seen += 1;
    saves.check_settled()?;
    if depth == 0 {
        return Ok(());
    }
    let ops = [
        Op::Submit,
        Op::Take(0),
        Op::Take(1),
        Op::Finish(0, true),
        Op::Finish(0, false),
        Op::Finish(1, true),
        Op::Finish(1, false),
    ];
    for op in ops {
        let mut next = saves;
        next.step(op)?;
        walk_saves(next, depth - 1, seen)?;
    }
    Ok(())
}

#[test]
fn every_interleaving_of_coalesced_saves_writes_newer_over_older_and_ends_on_the_newest() {
    let mut seen = 0;
    walk_saves(Saves::default(), 7, &mut seen).expect("ordering holds");
    assert!(seen > 900_000, "the walk covered {seen} states");
}

fn read(path: &Path) -> Vec<u8> {
    std::fs::read(path).expect("read")
}

fn object(bytes: &[u8]) -> bool {
    bytes.starts_with(b"{") && bytes.ends_with(b"}")
}

fn leftovers(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .expect("list")
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp") || name.starts_with(TEMP_PREFIX))
        .collect()
}

#[test]
fn a_process_killed_at_any_step_comes_back_with_the_newest_or_previous_snapshot() {
    let options = Options::keeping_backup(object);
    for steps in 0..=plan::KEEPING_BACKUP.len() {
        let dir = tempfile::tempdir().expect("dir");
        let target = dir.path().join("state.json");
        replace(&target, b"{1}", options).expect("first");
        replace(&target, b"{2}", options).expect("second");
        replace_then_stop_after(&target, b"{3}", options, steps).expect("staged");
        let recovered = read_recovering(&target, 1024, object).expect("read");
        assert_eq!(recovered.from, Source::Primary, "steps {steps}");
        let bytes = recovered.bytes.expect("bytes");
        assert!(
            bytes == b"{2}" || bytes == b"{3}",
            "steps {steps}: {bytes:?}"
        );
        std::fs::write(&target, b"{trunc").expect("corrupt");
        let recovered = read_recovering(&target, 1024, object).expect("read");
        assert_eq!(recovered.from, Source::Backup, "steps {steps}");
        assert!(recovered.primary_broken);
        let bytes = recovered.bytes.expect("bytes");
        assert!(
            bytes == b"{1}" || bytes == b"{2}",
            "steps {steps}: {bytes:?}"
        );
    }
}

#[test]
fn a_broken_primary_never_replaces_the_last_good_backup() {
    let dir = tempfile::tempdir().expect("dir");
    let target = dir.path().join("state.json");
    let options = Options::keeping_backup(object);
    replace(&target, b"{1}", options).expect("first");
    replace(&target, b"{2}", options).expect("second");
    std::fs::write(&target, b"").expect("truncate");
    replace(&target, b"{3}", options).expect("third");
    let backup = backup_path(&target).expect("backup");
    assert_eq!(read(&backup), b"{1}");
    assert_eq!(read(&target), b"{3}");
    assert!(leftovers(dir.path()).is_empty());
}

#[test]
fn a_missing_primary_reads_as_nothing_even_with_a_backup() {
    let dir = tempfile::tempdir().expect("dir");
    let target = dir.path().join("state.json");
    let options = Options::keeping_backup(object);
    replace(&target, b"{1}", options).expect("first");
    replace(&target, b"{2}", options).expect("second");
    std::fs::remove_file(&target).expect("delete");
    let recovered = read_recovering(&target, 1024, object).expect("read");
    assert_eq!(
        recovered,
        Recovered {
            bytes: None,
            from: Source::Nothing,
            primary_broken: false,
        }
    );
}

#[test]
fn a_failed_replace_keeps_the_old_file_and_leaves_no_temp_behind() {
    let dir = tempfile::tempdir().expect("dir");
    let target = dir.path().join("state.json");
    replace(&target, b"{1}", Options::PLAIN).expect("first");
    std::fs::create_dir(dir.path().join("folder.json")).expect("folder");
    std::fs::write(dir.path().join("folder.json").join("inside"), b"x").expect("inside");
    assert!(replace(&dir.path().join("folder.json"), b"{2}", Options::PLAIN).is_err());
    assert_eq!(read(&target), b"{1}");
    assert!(
        leftovers(dir.path()).is_empty(),
        "{:?}",
        leftovers(dir.path())
    );
    assert!(replace(&dir.path().join(".."), b"x", Options::PLAIN).is_err());
}

#[test]
fn a_replace_creates_missing_folders() {
    let dir = tempfile::tempdir().expect("dir");
    let target = dir.path().join("a").join("b").join("state.json");
    replace(&target, b"{1}", Options::PLAIN).expect("written");
    assert_eq!(read(&target), b"{1}");
}

#[cfg(unix)]
#[test]
fn private_files_and_their_backups_stay_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("dir");
    let target = dir.path().join("secrets.json");
    let options = Options::keeping_backup(object).private();
    replace(&target, b"{1}", options).expect("first");
    replace(&target, b"{2}", options).expect("second");
    for path in [target.clone(), backup_path(&target).expect("backup")] {
        let mode = std::fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{}", path.display());
    }
}

static WRITES: Mutex<Vec<(std::path::PathBuf, Vec<u8>)>> = Mutex::new(Vec::new());
static FAILURES_LEFT: Mutex<Vec<(std::path::PathBuf, u32)>> = Mutex::new(Vec::new());

fn logged_write(path: &Path, bytes: &[u8], options: Options) -> io::Result<()> {
    {
        let mut failures = FAILURES_LEFT.lock().unwrap();
        if let Some((_, left)) = failures.iter_mut().find(|(p, left)| p == path && *left > 0) {
            *left -= 1;
            return Err(io::Error::other("refused"));
        }
    }
    std::thread::sleep(Duration::from_millis(1));
    WRITES
        .lock()
        .unwrap()
        .push((path.to_path_buf(), bytes.to_vec()));
    replace(path, bytes, options)
}

fn written_to(path: &Path) -> Vec<u32> {
    WRITES
        .lock()
        .unwrap()
        .iter()
        .filter(|(p, _)| p == path)
        .map(|(_, bytes)| {
            std::str::from_utf8(bytes)
                .unwrap()
                .trim_matches(['{', '}'])
                .parse()
                .unwrap()
        })
        .collect()
}

#[test]
fn a_burst_of_saves_coalesces_and_lands_in_order_ending_on_the_newest() {
    let dir = tempfile::tempdir().expect("dir");
    let target = dir.path().join("state.json");
    let writer = Writer::new(logged_write);
    for n in 1..=200u32 {
        writer.submit(
            target.clone(),
            format!("{{{n}}}").into_bytes().into(),
            Options::keeping_backup(object),
        );
    }
    assert!(writer.flush(Duration::from_secs(10)));
    assert!(!writer.is_pending(&target));
    assert_eq!(read(&target), b"{200}");
    let order = written_to(&target);
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{order:?}");
    assert_eq!(order.last(), Some(&200));
    assert!(
        order.len() < 200,
        "a burst coalesces: {} writes",
        order.len()
    );
}

#[test]
fn a_refused_save_is_tried_again_and_flush_waits_for_it() {
    let dir = tempfile::tempdir().expect("dir");
    let target = dir.path().join("state.json");
    FAILURES_LEFT.lock().unwrap().push((target.clone(), 2));
    let writer = Writer::new(logged_write);
    writer.submit(target.clone(), b"{1}".to_vec().into(), Options::PLAIN);
    assert!(writer.flush(Duration::from_secs(10)));
    assert_eq!(read(&target), b"{1}");
}

#[test]
fn a_path_flush_never_waits_on_another_paths_refused_save() {
    let dir = tempfile::tempdir().expect("dir");
    let stuck = dir.path().join("stuck.json");
    let mine = dir.path().join("mine.json");
    let held = refuse_writes_to(&stuck);
    let writer = Writer::new(replace_durably);
    writer.submit(stuck.clone(), b"{stuck}".to_vec().into(), Options::PLAIN);
    writer.submit(mine.clone(), b"{mine}".to_vec().into(), Options::PLAIN);
    assert!(
        writer.flush_path(&mine, Duration::from_secs(10)),
        "another file's refused save held this file's flush"
    );
    assert_eq!(read(&mine), b"{mine}");
    assert!(writer.is_pending(&stuck), "the refused save is still owed");
    assert!(!writer.flush(Duration::from_millis(50)));
    drop(held);
    assert!(writer.flush_path(&stuck, Duration::from_secs(10)));
    assert_eq!(read(&stuck), b"{stuck}");
}

#[test]
fn saves_to_different_files_never_wait_on_each_other_and_all_land() {
    let dir = tempfile::tempdir().expect("dir");
    for n in 0..20u32 {
        save_later(
            dir.path().join(format!("{n}.json")),
            format!("{{{n}}}").into_bytes(),
            Options::PLAIN,
        );
    }
    for n in 0..20u32 {
        let path = dir.path().join(format!("{n}.json"));
        assert!(flush_path(&path, Duration::from_secs(10)));
        assert_eq!(read(&path), format!("{{{n}}}").as_bytes());
    }
}

#[test]
fn a_file_whose_name_fills_the_limit_is_still_written() {
    let dir = tempfile::tempdir().expect("dir");
    let target = dir.path().join(format!("{}.json", "n".repeat(240)));
    replace(&target, b"{1}", Options::PLAIN).expect("first");
    replace(&target, b"{2}", Options::PLAIN).expect("second");
    assert_eq!(read(&target), b"{2}");
    assert!(leftovers_named(dir.path()).is_empty());
}

fn leftovers_named(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .expect("list")
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(TEMP_PREFIX))
        .collect()
}

#[cfg(unix)]
fn within_seconds<T: Send + 'static>(run: impl FnOnce() -> T + Send + 'static) -> T {
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send(run());
    });
    finished
        .recv_timeout(Duration::from_secs(5))
        .expect("it returned instead of blocking on the pipe")
}

#[cfg(unix)]
#[test]
fn a_pipe_in_place_of_a_state_file_is_refused_without_blocking() {
    let dir = tempfile::tempdir().expect("dir");
    let target = dir.path().join("state.json");
    let name = std::ffi::CString::new(target.to_str().expect("utf-8")).expect("name");
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let reading = target.clone();
    let recovered = within_seconds(move || read_recovering(&reading, 1024, object));
    assert!(
        matches!(&recovered, Ok(r) if r.bytes.is_none() && r.from == Source::Nothing)
            || recovered.is_err(),
        "{recovered:?}"
    );
    let writing = target.clone();
    within_seconds(move || replace(&writing, b"{1}", Options::keeping_backup(object)))
        .expect("written over the pipe");
    assert_eq!(read(&target), b"{1}");
}

#[cfg(windows)]
#[test]
fn renames_reach_paths_past_the_old_windows_limit() {
    use std::os::windows::ffi::OsStrExt;
    let as_wide = |text: &str| {
        std::ffi::OsStr::new(text)
            .encode_wide()
            .collect::<Vec<u16>>()
    };
    let shown = |wide: Vec<u16>| String::from_utf16(&wide[..wide.len() - 1]).expect("utf-16");
    assert_eq!(
        shown(platform::verbatim(&as_wide(r"C:\data\state.json"))),
        r"\\?\C:\data\state.json"
    );
    assert_eq!(
        shown(platform::verbatim(&as_wide(r"\\server\share\state.json"))),
        r"\\?\UNC\server\share\state.json"
    );
    assert_eq!(
        shown(platform::verbatim(&as_wide(r"\\?\C:\data\state.json"))),
        r"\\?\C:\data\state.json"
    );
    let dir = tempfile::tempdir().expect("dir");
    let mut deep = dir.path().to_path_buf();
    while deep.as_os_str().len() < 300 {
        deep.push("a-folder-name-that-is-long");
    }
    let target = deep.join("state.json");
    replace(&target, b"{1}", Options::keeping_backup(object)).expect("first");
    replace(&target, b"{2}", Options::keeping_backup(object)).expect("second");
    let recovered = read_recovering(&target, 1024, object).expect("read");
    assert_eq!(recovered.bytes.as_deref(), Some(&b"{2}"[..]));
}

#[test]
fn a_replace_that_published_before_its_folder_sync_failed_reports_the_new_bytes_in_place() {
    let dir = tempfile::tempdir().expect("dir");
    let target = dir.path().join("state.json");
    replace(&target, b"{1}", Options::PLAIN).expect("first");
    let refusal = refuse_folder_sync_after_writing(&target);
    replace(&target, b"{2}", Options::PLAIN).expect("published, so the caller keeps the new state");
    assert_eq!(read(&target), b"{2}");
    assert!(replace_durably(&target, b"{3}", Options::PLAIN).is_err());
    assert_eq!(read(&target), b"{3}");
    drop(refusal);
    assert!(replace(&dir.path().join("x").join("y"), b"x", Options::PLAIN).is_ok());
}

#[test]
fn a_replace_that_fails_before_publishing_leaves_the_old_bytes() {
    let dir = tempfile::tempdir().expect("dir");
    let target = dir.path().join("state.json");
    replace(&target, b"{1}", Options::PLAIN).expect("first");
    let _refusal = refuse_writes_to(&target);
    assert!(replace(&target, b"{2}", Options::PLAIN).is_err());
    assert_eq!(read(&target), b"{1}");
}

#[test]
fn folders_created_for_a_save_are_synced_into_their_parents() {
    let dir = tempfile::tempdir().expect("dir");
    let target = dir.path().join("a").join("b").join("state.json");
    replace(&target, b"{1}", Options::PLAIN).expect("written");
    let synced = super::SYNCED_FOLDERS.lock().unwrap().clone();
    for folder in [
        dir.path().to_path_buf(),
        dir.path().join("a"),
        dir.path().join("a").join("b"),
    ] {
        assert!(
            synced.contains(&folder),
            "{} was not synced",
            folder.display()
        );
    }
}

static INLINE_FAILURES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn fails_once_then_writes(path: &Path, bytes: &[u8], options: Options) -> io::Result<()> {
    if INLINE_FAILURES.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
        return Err(io::Error::other("refused once"));
    }
    replace(path, bytes, options)
}

#[test]
fn a_save_that_failed_inline_with_no_worker_thread_lands_on_flush() {
    let dir = tempfile::tempdir().expect("dir");
    let target = dir.path().join("state.json");
    let writer = Writer::with_threads(fails_once_then_writes, false);
    writer.submit(target.clone(), b"{1}".to_vec().into(), Options::PLAIN);
    assert!(writer.is_pending(&target), "the refused save is still owed");
    assert!(writer.flush(Duration::from_secs(10)));
    assert_eq!(read(&target), b"{1}");
}

#[test]
fn a_queued_restore_is_skipped_once_the_file_is_valid_again() {
    let dir = tempfile::tempdir().expect("dir");
    let target = dir.path().join("state.json");
    std::fs::write(&target, b"{trunc").expect("tear");
    let writer = Writer::with_threads(replace_durably, false);
    let held = refuse_writes_to(&target);
    writer.submit_unless(
        target.clone(),
        b"{0}".to_vec().into(),
        Options::PLAIN,
        Some(object),
    );
    assert!(
        writer.is_pending(&target),
        "the refused restore is still owed"
    );
    drop(held);
    replace(&target, b"{2}", Options::PLAIN).expect("newer");
    assert!(writer.flush(Duration::from_secs(10)));
    assert_eq!(read(&target), b"{2}");
}

#[test]
fn a_restore_never_recreates_a_file_deleted_while_it_waited() {
    let dir = tempfile::tempdir().expect("dir");
    let target = dir.path().join("state.json");
    std::fs::write(&target, b"{trunc").expect("tear");
    let writer = Writer::with_threads(replace_durably, false);
    let held = refuse_writes_to(&target);
    writer.submit_unless(
        target.clone(),
        b"{0}".to_vec().into(),
        Options::PLAIN,
        Some(object),
    );
    drop(held);
    std::fs::remove_file(&target).expect("delete");
    assert!(writer.flush(Duration::from_secs(10)));
    assert!(!target.exists(), "a deleted file stays deleted");
}

#[test]
fn a_restore_never_replaces_a_save_still_waiting_to_land() {
    let dir = tempfile::tempdir().expect("dir");
    let target = dir.path().join("state.json");
    std::fs::write(&target, b"{trunc").expect("tear");
    let writer = Writer::with_threads(replace_durably, false);
    let held = refuse_writes_to(&target);
    writer.submit(target.clone(), b"{2}".to_vec().into(), Options::PLAIN);
    assert!(writer.is_pending(&target));
    writer.submit_unless(
        target.clone(),
        b"{0}".to_vec().into(),
        Options::PLAIN,
        Some(object),
    );
    drop(held);
    assert!(writer.flush(Duration::from_secs(10)));
    assert_eq!(read(&target), b"{2}");
}

#[test]
fn a_restore_retried_after_its_folder_sync_failed_finishes_that_sync() {
    let dir = tempfile::tempdir().expect("dir");
    let target = dir.path().join("state.json");
    std::fs::write(&target, b"{trunc").expect("tear");
    let writer = Writer::with_threads(replace_durably, false);
    let held = refuse_folder_sync_after_writing(&target);
    writer.submit_unless(
        target.clone(),
        b"{0}".to_vec().into(),
        Options::PLAIN,
        Some(object),
    );
    assert!(
        writer.is_pending(&target),
        "the unsynced restore is still owed"
    );
    assert_eq!(read(&target), b"{0}");
    drop(held);
    assert!(writer.flush(Duration::from_secs(10)));
    let synced = super::SYNCED_FOLDERS.lock().unwrap().clone();
    assert!(synced.contains(&dir.path().to_path_buf()));
}

#[test]
fn folders_left_by_a_failed_parent_sync_are_synced_on_the_next_save() {
    let dir = tempfile::tempdir().expect("dir");
    let target = dir.path().join("a").join("b").join("state.json");
    let held = super::refuse_parent_sync_for(&target);
    assert!(replace(&target, b"{1}", Options::PLAIN).is_err());
    drop(held);
    replace(&target, b"{1}", Options::PLAIN).expect("second try");
    let synced = super::SYNCED_FOLDERS.lock().unwrap().clone();
    for folder in [dir.path().to_path_buf(), dir.path().join("a")] {
        assert!(
            synced.contains(&folder),
            "{} was not synced",
            folder.display()
        );
    }
}

fn slow_write(path: &Path, bytes: &[u8], options: Options) -> io::Result<()> {
    let written = replace_durably(path, bytes, options);
    if written.is_ok() {
        std::thread::sleep(Duration::from_millis(300));
    }
    written
}

#[test]
fn an_inline_flush_stops_at_its_deadline_between_saves() {
    let dir = tempfile::tempdir().expect("dir");
    let writer = Writer::with_threads(slow_write, false);
    let targets: Vec<_> = (0..5)
        .map(|n| dir.path().join(format!("{n}.json")))
        .collect();
    let held: Vec<_> = targets.iter().map(|t| refuse_writes_to(t)).collect();
    for target in &targets {
        writer.submit(target.clone(), b"{1}".to_vec().into(), Options::PLAIN);
    }
    drop(held);
    let started = std::time::Instant::now();
    assert!(!writer.flush(Duration::from_millis(100)));
    assert!(
        started.elapsed() < Duration::from_millis(1000),
        "{:?}",
        started.elapsed()
    );
    assert!(writer.flush(Duration::from_secs(10)));
}

#[cfg(windows)]
#[test]
fn a_reader_holding_the_file_never_fails_its_replacement() {
    use std::io::Read;
    for options in [
        Options::PLAIN,
        Options::keeping_backup(|bytes: &[u8]| !bytes.is_empty()),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("kv.json");
        replace(&target, b"old", options).unwrap();
        replace(&target, b"older", options).unwrap();
        let mut reader = File::open(&target).unwrap();
        let backup = backup_path(&target).unwrap();
        let backup_reader = File::open(&backup).ok();
        replace_durably(&target, b"new", options)
            .expect("a reader holding the file never fails the write");
        let mut held = String::new();
        reader.read_to_string(&mut held).unwrap();
        assert_eq!(held, "older", "the reader keeps the bytes it opened");
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        drop(backup_reader);
        drop(reader);
        replace_durably(&target, b"newest", options).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"newest");
    }
}

#[cfg(windows)]
thread_local! {
    static SCANNER: std::cell::RefCell<(PathBuf, u32, Vec<File>)> = const {
        std::cell::RefCell::new((PathBuf::new(), 0, Vec::new()))
    };
}

#[cfg(windows)]
fn scan_staged_files(_: &[u8]) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    SCANNER.with_borrow_mut(|(dir, share, held)| {
        let staged = leftovers(dir);
        assert_eq!(
            staged.len(),
            1,
            "the new bytes are staged before publishing"
        );
        let mut options = std::fs::OpenOptions::new();
        held.extend(
            options
                .read(true)
                .share_mode(*share)
                .open(dir.join(&staged[0])),
        );
    });
    true
}

#[cfg(windows)]
#[test]
fn a_scanner_opening_the_staged_file_never_fails_its_replacement() {
    for share in 0..8 {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("event-journal.jsonl");
        replace(&target, b"old", Options::PLAIN).unwrap();
        SCANNER.set((dir.path().to_path_buf(), share, Vec::new()));
        let replaced = replace(&target, b"new", Options::keeping_backup(scan_staged_files));
        SCANNER.take();
        replaced.unwrap_or_else(|error| panic!("share mode {share}: {error}"));
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        assert!(leftovers(dir.path()).is_empty(), "share mode {share}");
    }
}

#[test]
fn a_flush_that_fails_after_the_rename_still_counts_as_published() {
    for options in [
        Options::PLAIN,
        Options::keeping_backup(|bytes: &[u8]| !bytes.is_empty()),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("kv.json");
        replace(&target, b"old", options).unwrap();
        let _refusal = refuse_settling_after_publishing(&target);
        replace(&target, b"new", options)
            .expect("once the new bytes are published an ordinary replace keeps its contract");
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        replace_durably(&target, b"newest", options)
            .expect_err("a durable replace reports the flush that failed after publishing");
        assert_eq!(std::fs::read(&target).unwrap(), b"newest");
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(TEMP_PREFIX))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }
}
