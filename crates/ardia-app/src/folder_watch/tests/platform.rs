use super::FolderWatcher;
use super::tests::{mkdir, tmp_sub, write_until_seen};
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
    watcher.watch(vec![watched.to_owned()]);
    assert!(watcher.watching());
    write_and_recv(file, rx, "watched folder event")
}

#[cfg(unix)]
pub(super) fn symlink_created(_rx: &mpsc::Receiver<Vec<String>>, _watched: &str) {
    std::thread::sleep(Duration::from_millis(800));
}

pub(super) fn intermediate_created(rx: &mpsc::Receiver<Vec<String>>, _watched: &str) {
    assert!(rx.recv_timeout(Duration::from_millis(500)).is_err());
}

fn write_and_recv(file: &Path, rx: &mpsc::Receiver<Vec<String>>, what: &str) -> Vec<String> {
    let mut got = None;
    write_until_seen(
        |touch| fs::write(file, touch.to_string()).unwrap(),
        || {
            got = rx.try_recv().ok();
            got.is_some()
        },
        what,
    );
    got.unwrap()
}

#[test]
fn a_change_handler_can_rewatch_and_flush_without_waiting_on_itself() {
    let (dir, folder) = tmp_sub("plugins");
    let other = dir.path().join("themes");
    mkdir(&other);
    let (tx, rx) = mpsc::channel();
    let tx = parking_lot::Mutex::new(tx);
    let slot: Arc<parking_lot::Mutex<Option<Arc<FolderWatcher>>>> = Arc::default();
    let inner = slot.clone();
    let other_path = other.to_str().unwrap().to_owned();
    let watcher = Arc::new(FolderWatcher::new(Box::new(move |paths| {
        if let Some(watcher) = inner.lock().clone() {
            watcher.watch(vec![other_path.clone()]);
            watcher.flush();
        }
        let _ = tx.lock().send(paths);
    })));
    *slot.lock() = Some(watcher.clone());
    watcher.watch(vec![folder.to_str().unwrap().to_owned()]);
    write_and_recv(&folder.join("p.json"), &rx, "handler rewatch");
    assert!(watcher.watching());
    write_and_recv(&other.join("t.json"), &rx, "switched folder");
    slot.lock().take();
    watcher.stop();
}
