use super::*;
use crate::folder_watch::tests::{mkdir, tmp_sub};
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

fn to_s(path: &Path) -> String {
    path.to_str().unwrap().to_owned()
}

fn rescan_event() -> notify::Event {
    notify::Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan)
}

fn watch_channel(paths: &[PathBuf]) -> (FolderWatcher, mpsc::Receiver<Vec<String>>, Vec<String>) {
    let roots: Vec<String> = paths.iter().map(|p| to_s(p)).collect();
    let (tx, rx) = mpsc::channel();
    let watcher = FolderWatcher::new(Box::new(move |hits| {
        let _ = tx.send(hits);
    }));
    watcher.watch(roots.clone());
    assert!(watcher.watching());
    (watcher, rx, roots)
}

fn expect_hit(rx: &mpsc::Receiver<Vec<String>>, roots: &[String], what: &str) {
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).expect(what), roots);
}

#[cfg(any(target_os = "linux", windows))]
fn verify_live_write(
    watcher: &FolderWatcher,
    rx: &mpsc::Receiver<Vec<String>>,
    roots: &[String],
    folder: &Path,
    what: &str,
) {
    watcher.flush();
    while rx.try_recv().is_ok() {}
    fs::write(folder.join("plugin.json"), "{}").unwrap();
    expect_hit(rx, roots, what);
}

#[test]
fn a_watcher_whose_delivery_thread_died_is_not_live() {
    let (_dir, root) = tmp_sub("plugins");
    let armed = Arc::new(AtomicBool::new(false));
    let watcher = FolderWatcher::new(Box::new({
        let armed = Arc::clone(&armed);
        move |_| {
            if armed.load(Ordering::Acquire) {
                panic!("a delivery that never returns");
            }
        }
    }));
    watcher.watch(vec![to_s(&root)]);
    assert!(watcher.watching());
    armed.store(true, Ordering::Release);
    noticed(&watcher.shared, Ok(rescan_event()));
    let deadline = Instant::now() + Duration::from_secs(10);
    while watcher.watching() {
        assert!(Instant::now() < deadline, "dead thread still reported live");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn rescan_and_partial_registration_retry() {
    let (dir, first) = tmp_sub("plugins");
    let second = dir.path().join("themes");
    mkdir(&second);
    let (watcher, rx, roots) = watch_channel(&[first.clone(), second.clone()]);
    noticed(&watcher.shared, Ok(rescan_event()));
    expect_hit(&rx, &roots, "rescan");

    let roots = [first, second.clone()].map(|p| Root::new(to_s(&p)));
    fs::remove_dir(&second).unwrap();
    let watcher = FolderWatcher::new(Box::new(|_| {}));
    let mut state = watcher.shared.state.lock();
    FolderWatcher::set_roots(&watcher.shared, &mut state, roots.to_vec(), false);
    assert!(state.streams.contains(&roots[0].stream) && !state.streams.contains(&roots[1].stream));

    mkdir(&second);
    FolderWatcher::set_roots(&watcher.shared, &mut state, roots.to_vec(), false);
    assert!(state.streams.contains(&roots[0].stream) && state.streams.contains(&roots[1].stream));
}

#[test]
fn a_watcher_callback_flushes_other_watchers_after_their_delivery() {
    let wait = Duration::from_secs(5);
    let deliver = |w: &FolderWatcher| {
        let change = Delivery::Changes {
            hits: vec!["changed".into()],
            refresh: false,
            reopen: false,
        };
        w.shared
            .deliveries
            .lock()
            .as_ref()
            .unwrap()
            .send(crate::counted::Counted::new(change))
            .unwrap();
    };
    let (in_second, second_started) = mpsc::channel();
    let (resume_second, resume) = mpsc::channel();
    let resume = Mutex::new(resume);
    let second = Arc::new(FolderWatcher::new(Box::new(move |_| {
        in_second.send(()).unwrap();
        resume.lock().recv_timeout(wait).unwrap();
    })));
    deliver(&second);
    second_started.recv_timeout(wait).unwrap();

    let (in_first, first_started) = mpsc::channel();
    let (flushed, finished) = mpsc::channel();
    let first = FolderWatcher::new(Box::new(move |_| {
        in_first.send(()).unwrap();
        second.flush();
        flushed.send(()).unwrap();
    }));
    deliver(&first);
    first_started.recv_timeout(wait).unwrap();
    let early = finished.recv_timeout(Duration::from_millis(250));
    resume_second.send(()).unwrap();
    assert_eq!(early, Err(mpsc::RecvTimeoutError::Timeout));
    finished.recv_timeout(wait).unwrap();
}

#[cfg(windows)]
#[test]
fn windows_missing_casing_and_directory_replacement_keep_watch_live() {
    let dir = tempfile::tempdir().unwrap();
    let requested = dir.path().join("configuration").join("plugins");
    let ancestor = dir.path().join("Configuration");
    let actual = ancestor.join("Plugins");
    let (watcher, rx, roots) = watch_channel(&[requested]);
    let created = |path: &Path| {
        notify::Event::new(EventKind::Create(notify::event::CreateKind::Folder))
            .add_path(fs::canonicalize(path).unwrap())
    };
    let unrelated = dir.path().join("Configuration-Old");
    mkdir(&unrelated);
    noticed(&watcher.shared, Ok(created(&unrelated)));
    watcher.flush();
    assert!(rx.try_recv().is_err());

    mkdir(&actual);
    noticed(&watcher.shared, Ok(created(&ancestor)));
    expect_hit(&rx, &roots, "the missing folder appeared");
    verify_live_write(&watcher, &rx, &roots, &actual, "reanchored folder write");

    let (dir, folder) = tmp_sub("plugins");
    let (watcher, rx, roots) = watch_channel(std::slice::from_ref(&folder));
    fs::rename(&folder, dir.path().join("plugins-old")).unwrap();
    mkdir(&folder);
    expect_hit(&rx, &roots, "replacement event");
    verify_live_write(&watcher, &rx, &roots, &folder, "replacement folder write");
}

#[cfg(target_os = "linux")]
#[test]
fn linux_non_utf8_rescan_failed_root_and_reanchoring() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let dir = tempfile::tempdir().unwrap();
    let folder = dir
        .path()
        .join(OsStr::from_bytes(b"config-\xff"))
        .join("chromium/NativeMessagingHosts");
    mkdir(&folder);
    let (tx, rx) = mpsc::channel();
    let watcher = FolderWatcher::new(Box::new(move |_| {
        let _ = tx.send(());
    }));
    watcher.watch_paths(vec![folder.clone()]);
    assert!(watcher.watching());
    crate::folder_watch::write_until_seen(
        |touch| fs::write(folder.join("host.json"), touch.to_string()).unwrap(),
        || rx.try_recv().is_ok(),
        "manifest change under non-UTF-8 folder",
    );

    let (dir, child) = tmp_sub("plugins/nested");
    let (watcher, rx, roots) = watch_channel(&[dir.path().join("plugins")]);
    {
        let mut state = watcher.shared.state.lock();
        let stream = state.roots[0].stream.clone();
        state.watcher.as_mut().unwrap().unwatch(&stream).unwrap();
    }
    noticed(&watcher.shared, Ok(rescan_event()));
    expect_hit(&rx, &roots, "rescan");
    fs::write(child.join("plugin.json"), "{}").unwrap();
    expect_hit(&rx, &roots, "write under rearmed root");

    let (_dir, folder) = tmp_sub("plugins");
    let watched = to_s(&folder);
    let root = Root::new(watched.clone());
    fs::remove_dir(&folder).unwrap();
    let watcher = FolderWatcher::new(Box::new(|_| {}));
    FolderWatcher::set_roots(
        &watcher.shared,
        &mut watcher.shared.state.lock(),
        vec![root],
        false,
    );
    assert!(watcher.shared.state.lock().watcher.is_some());
    assert!(!watcher.watching());
    mkdir(&folder);
    watcher.watch(vec![watched]);
    assert!(watcher.watching());

    let (dir, folder) = tmp_sub("config/addons/plugins");
    let (watcher, rx, roots) = watch_channel(std::slice::from_ref(&folder));
    fs::write(dir.path().join("unrelated.json"), "{}").unwrap();
    assert!(rx.recv_timeout(Duration::from_millis(250)).is_err());
    fs::rename(dir.path().join("config"), dir.path().join("config-old")).unwrap();
    expect_hit(&rx, &roots, "ancestor removal");
    mkdir(&folder);
    expect_hit(&rx, &roots, "leaf replacement");
    verify_live_write(&watcher, &rx, &roots, &folder, "replacement leaf write");

    let (_dir, folder) = tmp_sub("plugins");
    let roots = vec![to_s(&folder)];
    let (changes, rx) = mpsc::channel();
    let (resume, paused) = mpsc::channel();
    let paused = Mutex::new(paused);
    let first = AtomicBool::new(true);
    let watcher = FolderWatcher::new(Box::new(move |paths| {
        let _ = changes.send(paths);
        if first.swap(false, Ordering::Relaxed) {
            let _ = paused.lock().recv_timeout(Duration::from_secs(10));
        }
    }));
    watcher.watch(roots.clone());
    assert!(watcher.watching());
    noticed(&watcher.shared, Ok(rescan_event()));
    expect_hit(&rx, &roots, "rescan");
    fs::remove_dir(&folder).unwrap();
    mkdir(&folder);
    resume.send(()).unwrap();
    expect_hit(&rx, &roots, "folder removal");
    verify_live_write(&watcher, &rx, &roots, &folder, "replacement folder write");
}
