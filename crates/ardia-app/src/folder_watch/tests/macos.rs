use super::FolderWatcher;
use super::tests::{EVENT_CEILING, channel_watcher, expect_watched, tmp_sub, watch_single};
use std::fs;
use std::path::Path;
use std::sync::{Arc, mpsc};
use std::time::Duration;

pub(super) fn watch_and_write(
    watcher: &FolderWatcher,
    file: &Path,
    watched: &str,
    rx: &mpsc::Receiver<Vec<String>>,
) -> Vec<String> {
    let release = watcher.hold_queue();
    watcher.watch(vec![watched.to_owned()]);
    fs::write(file, "x").unwrap();
    std::thread::sleep(Duration::from_secs(1));
    release.send(()).unwrap();
    assert!(watcher.watching());
    rx.recv_timeout(EVENT_CEILING).expect("no event")
}

pub(super) fn symlink_created(rx: &mpsc::Receiver<Vec<String>>, watched: &str) {
    expect_watched(rx, watched, "root event through symlink");
}

pub(super) fn intermediate_created(rx: &mpsc::Receiver<Vec<String>>, watched: &str) {
    expect_watched(rx, watched, "reanchor event on intermediate folder");
}

#[test]
fn a_watch_queued_before_the_last_handle_drops_on_its_queue_starts_no_stream() {
    let (_dir, folder) = tmp_sub("Shared");
    let (watcher, rx, watched) = channel_watcher(&folder);
    let watcher = Arc::new(watcher);
    let streams = watcher.live_streams();
    let release = watcher.hold_queue();
    let last = Arc::clone(&watcher);
    watcher.on_its_queue(move || {
        last.watch(vec![watched]);
        drop(last);
    });
    drop(watcher);
    release.send(()).unwrap();
    assert_eq!(
        rx.recv_timeout(EVENT_CEILING),
        Err(mpsc::RecvTimeoutError::Disconnected),
        "the change handler outlived its watcher"
    );
    assert_eq!(
        streams.load(std::sync::atomic::Ordering::Acquire),
        0,
        "a stream outlived its watcher and points at freed memory"
    );
}

#[test]
fn dropping_watchers_on_and_off_their_queue_under_writes_leaves_no_stream() {
    let (_dir, folder) = tmp_sub("Shared");
    let watched = folder.to_str().unwrap().to_owned();
    let writer_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let writer = std::thread::spawn({
        let folder = folder.clone();
        let writer_stop = Arc::clone(&writer_stop);
        move || {
            for touch in 0u64.. {
                if writer_stop.load(std::sync::atomic::Ordering::Acquire) {
                    break;
                }
                let _ = fs::write(folder.join(format!("{}.webloc", touch % 8)), "x");
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    });
    struct WriterGuard {
        stop: Arc<std::sync::atomic::AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
    }
    impl Drop for WriterGuard {
        fn drop(&mut self) {
            self.stop.store(true, std::sync::atomic::Ordering::Release);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }
    let mut writer = WriterGuard {
        stop: writer_stop,
        thread: Some(writer),
    };
    let mut torn_down = Vec::new();
    for round in 0..64u32 {
        let (watcher, rx, _) = channel_watcher(&folder);
        let watcher = Arc::new(watcher);
        let streams = watcher.live_streams();
        watcher.watch(vec![watched.clone()]);
        assert!(watcher.watching(), "round {round} never started a stream");
        if round.is_multiple_of(2) {
            let release = watcher.hold_queue();
            let last = Arc::clone(&watcher);
            let again = watched.clone();
            watcher.on_its_queue(move || {
                last.watch(vec![again]);
                last.rearm();
                drop(last);
            });
            drop(watcher);
            release.send(()).unwrap();
        } else {
            watcher.rearm();
            drop(watcher);
        }
        torn_down.push((round, rx, streams));
    }
    for (round, rx, streams) in torn_down {
        let deadline = std::time::Instant::now() + EVENT_CEILING;
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            match rx.recv_timeout(left) {
                Ok(_) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    panic!("round {round}'s change handler outlived its watcher")
                }
            }
        }
        assert_eq!(
            streams.load(std::sync::atomic::Ordering::Acquire),
            0,
            "round {round}'s stream outlived its watcher"
        );
    }
    writer
        .stop
        .store(true, std::sync::atomic::Ordering::Release);
    writer.thread.take().unwrap().join().unwrap();
}

#[test]
fn an_ancestor_rename_seen_before_root_changed_still_reports_the_watched_folder() {
    const RENAMED_DIRECTORY: u32 = 0x0002_0800;
    let (dir, parent) = tmp_sub("config");
    let (watcher, rx, watched) = watch_single(&parent.join("plugins"));
    let real_parent = fs::canonicalize(&parent).unwrap();
    let (batch_done, batches) = mpsc::channel();
    let release = watcher.hold_queue();
    watcher.deliver_on_its_queue(
        vec![
            (real_parent.clone(), RENAMED_DIRECTORY),
            (real_parent.with_file_name("config-old"), RENAMED_DIRECTORY),
        ],
        move || {
            let _ = batch_done.send(());
        },
    );
    fs::rename(&parent, dir.path().join("config-old")).unwrap();
    release.send(()).unwrap();
    batches
        .recv_timeout(EVENT_CEILING)
        .expect("the rename batch never ran");
    assert_eq!(
        rx.try_recv(),
        Ok(vec![watched]),
        "a rename batch that reanchors the stream before ROOT_CHANGED arrives must still report the folder"
    );
}
