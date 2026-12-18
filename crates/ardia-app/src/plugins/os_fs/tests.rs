use super::*;

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

#[cfg(windows)]
#[test]
fn win32_verbatim_and_unc_paths_strip_their_prefix() {
    assert_eq!(
        strip_verbatim_str(r"\\?\C:\Users\me\plugin"),
        r"C:\Users\me\plugin"
    );
    assert_eq!(
        strip_verbatim_str(r"\\?\UNC\server\share\plugin"),
        r"\\server\share\plugin"
    );
}

#[test]
fn this_process_is_live_since_now() {
    assert!(process_live_since(std::process::id(), now_secs()));
}

#[test]
fn a_holder_is_known_by_its_start_and_not_by_the_wall_clock() {
    let me = std::process::id();
    let token = process_start_token(me).expect("this process has a start token");
    assert_eq!(
        process_start_token(me),
        Some(token.clone()),
        "the token is stable"
    );
    assert!(holder_still_running(me, Some(&token)));
    assert!(
        holder_still_running(me, None),
        "a file with no token trusts a live pid"
    );
    assert!(
        !holder_still_running(me, Some("1.000000")),
        "a reused pid with another start is not the holder"
    );
    assert!(!holder_still_running(u32::MAX - 7, None));
    assert_eq!(
        parse_holder(&holder_text(me)),
        Some((me, Some(token.as_str())))
    );
    assert_eq!(parse_holder("42\n"), Some((42, None)));
    assert_eq!(parse_holder("0 1"), None);
    assert_eq!(parse_holder("42 1 2"), None);
    assert_eq!(parse_holder(""), None);
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn a_lease_written_before_this_process_started_belongs_to_a_reused_pid() {
    assert!(!process_live_since(std::process::id(), 0));
}

#[test]
fn a_pid_of_zero_or_one_that_never_existed_is_not_live() {
    assert!(!process_live_since(0, now_secs()));
    assert!(!process_live_since(u32::MAX - 7, now_secs()));
}

#[test]
fn an_exited_child_no_longer_counts_as_live() {
    let mut child = if cfg!(windows) {
        std::process::Command::new("cmd")
            .args(["/C", "exit 0"])
            .spawn()
    } else {
        std::process::Command::new("/bin/sh")
            .args(["-c", "exit 0"])
            .spawn()
    }
    .unwrap();
    let pid = child.id();
    child.wait().unwrap();
    assert!(!process_live_since(pid, now_secs()));
}

#[test]
fn a_second_lock_on_the_same_file_waits_its_turn() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(".lock");
    let open = || {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .unwrap()
    };
    let held = FileLock::acquire(open()).expect("first lock");
    assert!(matches!(FileLock::try_acquire(open()), TryLock::Busy(_)));
    drop(held);
    assert!(matches!(FileLock::try_acquire(open()), TryLock::Held(_)));
}

#[test]
fn a_pointer_swaps_reads_back_and_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let folder = std::fs::canonicalize(dir.path()).unwrap();
    assert_eq!(pointer::read(&folder, "current"), None);
    assert!(pointer::swap(&folder, "current", "1.0.0-abc"));
    assert_eq!(
        pointer::read(&folder, "current").as_deref(),
        Some("1.0.0-abc")
    );
    assert!(pointer::swap(&folder, "current", "2.0.0-def"));
    assert_eq!(
        pointer::read(&folder, "current").as_deref(),
        Some("2.0.0-def")
    );
    assert!(pointer::remove(&folder, "current"));
    assert_eq!(pointer::read(&folder, "current"), None);
    assert!(!pointer::remove(&folder, "current"));
}

#[cfg(unix)]
#[test]
fn a_pointer_publish_never_overwrites_an_entry_that_appears_during_staging() {
    for existing in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        let handle = ardia_fs::atomic::open_dir_no_follow(folder).unwrap();
        let entry = folder.join("current");
        if existing {
            assert!(pointer::swap(folder, "current", "old"));
        }
        let outcome = pointer::replace_at(&handle, "current", b"new", None, || {
            if existing {
                std::fs::remove_file(&entry).unwrap();
            }
            std::fs::write(&entry, b"other").unwrap();
        });
        assert_ne!(outcome, Swapped::Done);
        assert_eq!(std::fs::read(entry).unwrap(), b"other");
        assert_eq!(std::fs::read_dir(folder).unwrap().count(), 1);
    }
}

#[test]
fn a_pointer_never_replaces_a_real_folder() {
    let dir = tempfile::tempdir().unwrap();
    let folder = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::create_dir(folder.join("current")).unwrap();
    assert!(!pointer::swap(&folder, "current", "1.0.0"));
    assert!(folder.join("current").is_dir());
    assert!(!pointer::remove(&folder, "current"));
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_linux_lease_holds_for_any_live_process_whatever_the_clock_did() {
    assert!(process_live_since(std::process::id(), 0));
    let live = "42 (my (app) 1) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 25000 0";
    assert!(platform::live_from_stat(live.as_bytes()));
    let zombie = "42 (my (app) 1) Z 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 25000 0";
    assert!(!platform::live_from_stat(zombie.as_bytes()));
    let dead = "42 (app) X 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 25000 0";
    assert!(!platform::live_from_stat(dead.as_bytes()));
    assert_eq!(
        platform::start_from_stat(live.as_bytes()),
        Some("25000".to_owned())
    );
    assert_eq!(platform::start_from_stat(zombie.as_bytes()), None);
    assert_eq!(platform::start_from_stat(b"42 (app) S 1 2"), None);
    assert!(!platform::live_from_stat(b"42 (app"));
    assert!(platform::live_from_stat(
        b"42 (\xff\xfe) caf\xc3) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 25000 0"
    ));
    assert!(!platform::live_from_stat(
        b"42 (\xff) Z\xfe) Z 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 25000 0"
    ));
}
