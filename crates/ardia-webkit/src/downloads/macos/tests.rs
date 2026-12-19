use super::*;

#[test]
fn download_errors_use_only_known_domains_and_codes() {
    use DownloadFailureReason::*;
    for (errno, reason) in [
        (libc::EACCES, AccessDenied),
        (libc::ENOSPC, DiskFull),
        (libc::ENAMETOOLONG, PathTooLong),
        (libc::EFBIG, FileTooLarge),
    ] {
        assert_eq!(
            file_failure(&std::io::Error::from_raw_os_error(errno)),
            Some(reason)
        );
    }
    assert_eq!(
        failure_phase("NSPOSIXErrorDomain", libc::ENOSPC as isize),
        Phase::Failed(Some(DiskFull))
    );
    assert_eq!(
        failure_phase("NSCocoaErrorDomain", 513),
        Phase::Failed(Some(AccessDenied))
    );
    assert_eq!(
        failure_phase("NSURLErrorDomain", -1009),
        Phase::Failed(Some(Network))
    );
    assert_eq!(failure_phase("NSURLErrorDomain", -999), Phase::Cancelled);
    assert_eq!(failure_phase("other", -1009), Phase::Failed(None));
}

#[test]
fn background_progress_changes_coalesce_into_one_tick_and_rearm_after_each_tick() {
    use std::sync::Arc;
    use std::sync::mpsc;
    let latch = Arc::new(TickLatch::new());
    let (round, rounds) = mpsc::channel::<()>();
    let (dispatched, dispatches) = mpsc::channel::<usize>();
    let background = Arc::clone(&latch);
    let observer = std::thread::spawn(move || {
        for () in rounds {
            let queued = (0..5).filter(|_| background.arm()).count();
            if dispatched.send(queued).is_err() {
                return;
            }
        }
    });
    for _ in 0..3 {
        round.send(()).unwrap();
        assert_eq!(dispatches.recv().unwrap(), 1);
        latch.release();
    }
    drop(round);
    observer.join().unwrap();
}

#[test]
fn native_classes_match_their_protocols() {
    use objc2::ClassType as _;
    crate::platform::native_audit::assert_signatures(
        DownloadDelegate::class(),
        &[
            (
                "download:decideDestinationUsingResponse:suggestedFilename:completionHandler:",
                "v@:@@@@?",
            ),
            ("downloadDidFinish:", "v@:@"),
            ("download:didFailWithError:resumeData:", "v@:@@@"),
            (
                "observeValueForKeyPath:ofObject:change:context:",
                "v@:@@@^v",
            ),
        ],
    );
}

#[test]
fn a_download_destination_is_never_answered_off_the_main_thread_and_is_cancelled_at_quit() {
    use std::cell::RefCell;
    use std::rc::Rc;
    type Answered = Rc<RefCell<Vec<(Option<PathBuf>, bool)>>>;
    let got: Answered = Rc::new(RefCell::new(Vec::new()));
    let waiting = |got: &Answered| {
        let seen = Rc::clone(got);
        Destination {
            accept: Box::new(move |target, replacing| seen.borrow_mut().push((target, replacing))),
            fallback: PathBuf::from("/tmp"),
            name: "f.zip".into(),
        }
    };
    let id = park_destination(waiting(&got)).unwrap();
    give_destination(id, Some(PathBuf::from("/tmp/x")), true);
    assert!(
        got.borrow().is_empty(),
        "a test thread isn't the main thread, so the answer waits for it"
    );
    answer_waiting_destinations();
    assert_eq!(
        *got.borrow(),
        vec![(None, false)],
        "a waiting download is cancelled at quit"
    );
    finish_destination(id, Some(PathBuf::from("/tmp/late")), true);
    assert_eq!(
        got.borrow().len(),
        1,
        "a save panel answering after quit does nothing"
    );
    assert_eq!(park_destination(waiting(&got)), None);
    assert_eq!(
        got.borrow().last(),
        Some(&(None, false)),
        "a download asking after quit is cancelled at once"
    );
}

#[test]
fn a_file_put_in_the_target_after_the_check_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("a.txt");
    std::fs::write(&target, "old").unwrap();
    let chosen = identity(&target);
    let staged = dir.path().join("staged");
    std::fs::write(&staged, "download").unwrap();
    let swap_target = target.clone();
    let placed = place_checked(
        &staged,
        &target,
        chosen,
        move || {
            std::fs::remove_file(&swap_target).unwrap();
            std::fs::write(&swap_target, "saved meanwhile").unwrap();
        },
        || {},
    );
    assert_eq!(placed, Some(dir.path().join("a (1).txt")));
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "saved meanwhile");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a (1).txt")).unwrap(),
        "download"
    );
    assert!(!staged.exists());
}

#[test]
fn a_file_saved_meanwhile_survives_when_the_replace_cannot_be_undone() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Downloads");
    std::fs::create_dir_all(&folder).unwrap();
    let target = folder.join("a.txt");
    std::fs::write(&target, "old").unwrap();
    let chosen = identity(&target);
    let staging = folder.join(".ardia-download-s33");
    std::fs::create_dir_all(&staging).unwrap();
    let staged = staging.join("a.txt");
    std::fs::write(&staged, "download").unwrap();
    let swap_target = target.clone();
    let locked = folder.clone();
    let placed = settle_staged(
        &staging,
        &staged,
        &target,
        chosen,
        move || {
            std::fs::remove_file(&swap_target).unwrap();
            std::fs::write(&swap_target, "saved meanwhile").unwrap();
        },
        move || {
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
        },
    );
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
    let kept = [staged, folder.join("a (1).txt")]
        .iter()
        .any(|p| std::fs::read_to_string(p).ok().as_deref() == Some("saved meanwhile"));
    assert!(kept, "the file saved meanwhile is still on disk");
    assert_eq!(placed.unwrap(), target);
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "download");
}

#[test]
fn a_confirmed_replace_overwrites_the_chosen_file() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("a.txt");
    std::fs::write(&target, "old").unwrap();
    let chosen = identity(&target);
    assert!(chosen.is_some());
    let staged = dir.path().join("staged");
    std::fs::write(&staged, "new").unwrap();
    assert_eq!(place(&staged, &target, chosen), Some(target.clone()));
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
    assert!(!dir.path().join("a (1).txt").exists());

    let again = dir.path().join("again");
    std::fs::write(&again, "newer").unwrap();
    std::fs::remove_file(&target).unwrap();
    std::fs::write(&target, "someone else's").unwrap();
    let other = dir.path().join("other");
    std::fs::write(&other, "x").unwrap();
    let swapped = identity(&other);
    assert_eq!(
        place(&again, &target, swapped),
        Some(dir.path().join("a (1).txt"))
    );
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "someone else's");
    assert_eq!(
        place(&other, &target, None),
        Some(dir.path().join("a (2).txt"))
    );
}
