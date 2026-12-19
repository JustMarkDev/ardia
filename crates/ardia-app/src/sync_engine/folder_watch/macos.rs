use super::tests::enabled_engine;
use super::*;

#[test]
fn cold_registration_rebuilds_a_failed_watcher_once_without_a_status_change() {
    let data = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let (_store, engine) = enabled_engine(data.path(), folder.path());
    let watch = SyncFolderWatch::default();
    let mut attempts = Vec::new();
    watch.register(&engine, || {
        let watcher = SyncFolderWatch::watcher(&engine);
        watcher.refuse_streams(attempts.is_empty());
        attempts.push(watcher.clone());
        watcher
    });
    assert_eq!(attempts.len(), 2);
    assert!(!attempts[0].watching());
    assert!(attempts[1].watching());
    assert_eq!(watch.watched().as_deref(), folder.path().to_str());
    SyncFolderWatch::stop(watch.stop_handle());
    assert!(!attempts[1].watching());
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
    let watch = SyncFolderWatch::default();
    watch.inner.lock().watcher = Some(watcher.clone());

    SyncFolderWatch::watch_target(&mut watch.inner.lock(), Some(old_folder.clone()));
    assert_eq!(watch.watched().as_deref(), Some(old_folder.as_str()));
    assert!(watcher.watching());

    watcher.refuse_streams(true);
    SyncFolderWatch::watch_target(&mut watch.inner.lock(), Some(new_folder.clone()));
    assert!(watch.watched().is_none());
    assert!(!watcher.watching());

    watcher.refuse_streams(false);
    SyncFolderWatch::watch_target(&mut watch.inner.lock(), Some(new_folder.clone()));
    assert_eq!(watch.watched().as_deref(), Some(new_folder.as_str()));
    assert!(watcher.watching());

    watcher.refuse_streams(true);
    SyncFolderWatch::watch_target(&mut watch.inner.lock(), Some(old_folder));
    assert!(watch.watched().is_none());
    watcher.refuse_streams(false);
    watcher.watch(vec![new_folder]);
    assert!(watcher.watching());
    SyncFolderWatch::watch_target(&mut watch.inner.lock(), None);
    assert!(!watcher.watching());
}
