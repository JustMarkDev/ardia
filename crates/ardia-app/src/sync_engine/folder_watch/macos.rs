use super::tests::enabled_engine;
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

#[test]
fn cold_registration_rebuilds_a_failed_watcher_once_without_a_status_change() {
    let data = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let (_store, engine) = enabled_engine(data.path(), folder.path());
    let watch = SyncFolderWatch::default();
    let attempts = Arc::new(Mutex::new(Vec::new()));
    let made = Arc::clone(&attempts);
    let weak = Arc::downgrade(&engine);
    watch.start_with(&engine, move || {
        let watcher = SyncFolderWatch::watcher(&weak);
        let mut made = made.lock();
        watcher.refuse_streams(made.is_empty());
        made.push(watcher.clone());
        watcher
    });
    watch.settle();
    let attempts = attempts.lock().clone();
    assert_eq!(attempts.len(), 2);
    assert!(!attempts[0].watching());
    assert!(attempts[1].watching());
    SyncFolderWatch::stop(watch.stop_handle());
    watch.wait_for_end();
    assert!(!attempts[1].watching());
}

#[test]
fn a_sync_toggle_and_a_quit_return_while_the_watchers_queue_is_stuck() {
    let data = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let (_store, engine) = enabled_engine(data.path(), folder.path());
    let watch = SyncFolderWatch::default();
    let watcher = SyncFolderWatch::watcher(&Arc::downgrade(&engine));
    let kept = watcher.clone();
    watch.start_with(&engine, move || kept.clone());
    watch.settle();
    assert!(watcher.watching());

    let gave_up = Arc::new(AtomicBool::new(false));
    let (release, held) = std::sync::mpsc::channel::<()>();
    let late = Arc::clone(&gave_up);
    watcher.on_its_queue(move || {
        if held.recv_timeout(Duration::from_secs(5)).is_err() {
            late.store(true, Ordering::SeqCst);
        }
    });
    let toggled = watch.clone();
    engine.set_sink(Arc::new(move |_| toggled.follow_folder()));
    engine.queue_type_synced("bookmarks", false);
    SyncFolderWatch::stop(watch.stop_handle());
    assert!(
        !gave_up.load(Ordering::SeqCst),
        "the caller waited for the watcher's queue"
    );
    release.send(()).unwrap();
    watch.wait_for_end();
    assert!(!watcher.watching());
}

#[test]
fn failed_switch_to_a_new_folder_drops_the_old_stream_and_retries() {
    let old_dir = tempfile::tempdir().unwrap();
    let new_dir = tempfile::tempdir().unwrap();
    let old_folder = old_dir.path().to_string_lossy().into_owned();
    let new_folder = new_dir.path().to_string_lossy().into_owned();
    let watcher = Arc::new(FolderWatcher::with_changed_paths(
        Duration::from_millis(25),
        Box::new(|_| {}),
    ));
    let mut follower = Follower::new(watcher.clone());

    assert_eq!(follower.follow(Some(old_folder.clone())), Followed::Started);
    assert_eq!(
        follower.follow(Some(old_folder.clone())),
        Followed::Unchanged
    );

    watcher.refuse_streams(true);
    assert_eq!(follower.follow(Some(new_folder.clone())), Followed::Failed);
    assert!(!watcher.watching());

    watcher.refuse_streams(false);
    assert_eq!(follower.follow(Some(new_folder)), Followed::Started);

    watcher.refuse_streams(true);
    assert_eq!(follower.follow(Some(old_folder.clone())), Followed::Failed);
    watcher.refuse_streams(false);
    assert_eq!(follower.follow(Some(old_folder)), Followed::Started);
    assert_eq!(follower.follow(None), Followed::Idle);
    assert!(!watcher.watching());
}
