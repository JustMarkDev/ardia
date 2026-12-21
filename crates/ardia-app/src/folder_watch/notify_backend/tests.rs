use super::*;
use crate::folder_watch::streams::{self, WatchMode};
use crate::folder_watch::tests::{mkdir, tmp_sub};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

static WATCH_REBUILD_STRESS: Mutex<()> = Mutex::new(());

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

fn changed_paths_channel(paths: &[PathBuf]) -> (FolderWatcher, mpsc::Receiver<Vec<String>>) {
    let (tx, rx) = mpsc::channel();
    let watcher = FolderWatcher::with_changed_paths(
        Duration::ZERO,
        Box::new(move |hits| {
            let _ = tx.send(hits);
        }),
    );
    watcher.watch_paths(paths.to_vec());
    assert!(watcher.watching());
    (watcher, rx)
}

fn held_clock(watcher: &FolderWatcher) -> Arc<Mutex<Duration>> {
    let start = Instant::now();
    let offset = Arc::new(Mutex::new(Duration::ZERO));
    watcher.shared.clock.set({
        let offset = Arc::clone(&offset);
        move || start + *offset.lock()
    });
    offset
}

fn expect_hit(rx: &mpsc::Receiver<Vec<String>>, roots: &[String], what: &str) {
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).expect(what), roots);
}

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
    let _guard = WATCH_REBUILD_STRESS.lock();
    let (dir, first) = tmp_sub("plugins");
    let second = dir.path().join("themes");
    mkdir(&second);
    let (watcher, rx, roots) = watch_channel(&[first.clone(), second.clone()]);
    noticed(&watcher.shared, Ok(rescan_event()));
    expect_hit(&rx, &roots, "rescan");
    drop(watcher);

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
fn a_missing_folder_watches_its_parent_alone_until_it_appears() {
    let (dir, sibling) = tmp_sub("config/other-app/Default/Extensions");
    let config = fs::canonicalize(dir.path().join("config")).unwrap();
    let chrome = dir.path().join("config/google-chrome");
    let missing = chrome.join("NativeMessagingHosts");
    let root = Root::new(missing.clone());
    assert_eq!(root.stream, config);
    assert_eq!(
        streams::stream_mode(std::slice::from_ref(&root), &root.stream),
        WatchMode::NonRecursive
    );
    let (watcher, rx, roots) = watch_channel(std::slice::from_ref(&missing));
    {
        let state = watcher.shared.state.lock();
        #[cfg(windows)]
        assert!(state.streams.contains(&config));
        #[cfg(not(windows))]
        {
            assert!(state.watcher.is_none());
            assert!(!inotify_masks(&config).is_empty());
        }
        assert!(
            !state
                .streams
                .iter()
                .any(|p| p.starts_with(config.join("other-app")))
        );
    }
    fs::write(sibling.join("noise.json"), "{}").unwrap();
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());

    mkdir(&chrome);
    let chrome_canon = fs::canonicalize(&chrome).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        watcher.flush();
        if watcher.shared.state.lock().roots[0].stream == chrome_canon {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "watcher did not step down to intermediate dir"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(rx.try_recv().is_err());
    {
        let root = watcher.shared.state.lock().roots[0].clone();
        assert_eq!(root.stream, chrome_canon);
        assert_ne!(root.stream, root.real);
        assert_eq!(
            streams::stream_mode(std::slice::from_ref(&root), &root.stream),
            WatchMode::NonRecursive
        );
    }

    mkdir(missing.join("demo"));
    expect_hit(&rx, &roots, "the missing folder appeared");
    watcher.flush();
    let root = watcher.shared.state.lock().roots[0].clone();
    assert_eq!(root.stream, root.real);
    assert_eq!(
        streams::stream_mode(std::slice::from_ref(&root), &root.stream),
        WatchMode::Recursive
    );
    verify_live_write(
        &watcher,
        &rx,
        &roots,
        &missing.join("demo"),
        "write below the folder once it appeared",
    );
}

#[test]
fn repeated_rescans_rebuild_the_watch_at_a_growing_gap() {
    let _guard = WATCH_REBUILD_STRESS.lock();
    let (_dir, folder) = tmp_sub("plugins");
    let (watcher, rx, roots) = watch_channel(std::slice::from_ref(&folder));
    let offset = held_clock(&watcher);
    let rebuilt = || watcher.shared.state.lock().backoff.rebuilt;
    let mut rebuilds = Vec::new();
    for second in (0..1200u64).chain(1499..1503) {
        let before = rebuilt();
        *offset.lock() = Duration::from_secs(second);
        for _ in 0..3 {
            noticed(&watcher.shared, Ok(rescan_event()));
        }
        watcher.flush();
        if rebuilt() != before {
            rebuilds.push(second);
        }
        assert!(rx.try_iter().filter(|hit| *hit == roots).count() >= 3);
    }
    assert_eq!(
        rebuilds,
        [
            0, 1, 3, 7, 15, 31, 63, 127, 255, 511, 811, 1111, 1499, 1500, 1502
        ]
    );
    verify_live_write(&watcher, &rx, &roots, &folder, "write after the storm");
}

#[cfg(not(windows))]
#[test]
fn a_held_back_rescan_repairs_the_watch_at_its_deadline() {
    let _guard = WATCH_REBUILD_STRESS.lock();
    let (_dir, nested) = tmp_sub("plugins/nested");
    let nested = fs::canonicalize(nested).unwrap();
    let (watcher, rx) = changed_paths_channel(&[nested.parent().unwrap().to_path_buf()]);
    let offset = held_clock(&watcher);
    noticed(&watcher.shared, Ok(rescan_event()));
    watcher.flush();
    let mut state = watcher.shared.state.lock();
    state.watcher.as_mut().unwrap().unwatch(&nested).unwrap();
    drop(state);
    noticed(&watcher.shared, Ok(rescan_event()));
    watcher.flush();
    *offset.lock() = Duration::from_secs(2);
    let file = nested.join("plugin.json");
    crate::folder_watch::write_until_seen(
        |touch| fs::write(&file, touch.to_string()).unwrap(),
        || rx.try_iter().flatten().any(|hit| hit == to_s(&file)),
        "nested write once the held back rescan is due",
    );
}

#[cfg(not(windows))]
#[test]
fn an_overdue_repair_runs_even_while_ordinary_writes_are_queued() {
    let _guard = WATCH_REBUILD_STRESS.lock();
    let (_dir, nested) = tmp_sub("plugins/nested");
    let nested = fs::canonicalize(nested).unwrap();
    let root = nested.parent().unwrap().to_path_buf();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Mutex::new(release_rx);
    let (hits_tx, hits_rx) = mpsc::channel();
    let blocked = std::sync::atomic::AtomicBool::new(false);
    let watcher = FolderWatcher::with_changed_paths(
        Duration::ZERO,
        Box::new(move |hits| {
            if hits.iter().any(|h| h.ends_with("gate.txt"))
                && !blocked.swap(true, std::sync::atomic::Ordering::SeqCst)
            {
                let _ = entered_tx.send(());
                let _ = release_rx.lock().recv();
            }
            let _ = hits_tx.send(hits);
        }),
    );
    watcher.watch_paths(vec![root.clone()]);
    let offset = held_clock(&watcher);
    noticed(&watcher.shared, Ok(rescan_event()));
    watcher.flush();
    let mut state = watcher.shared.state.lock();
    state.watcher.as_mut().unwrap().unwatch(&nested).unwrap();
    drop(state);
    noticed(&watcher.shared, Ok(rescan_event()));
    watcher.flush();
    while hits_rx.try_recv().is_ok() {}
    let gate = root.join("gate.txt");
    deliver(
        &watcher.shared,
        crate::counted::Counted::new(Delivery::Changes {
            hits: vec![gate],
            refresh: false,
            reopen: false,
            rescan: false,
        }),
    );
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("callback entered");
    let noise = root.join("noise.txt");
    for _ in 0..3 {
        deliver(
            &watcher.shared,
            crate::counted::Counted::new(Delivery::Changes {
                hits: vec![noise.clone()],
                refresh: false,
                reopen: false,
                rescan: false,
            }),
        );
    }
    *offset.lock() = Duration::from_secs(2);
    let _ = release_tx.send(());
    watcher.flush();
    let mut seen = Vec::new();
    while let Ok(batch) = hits_rx.try_recv() {
        seen.extend(batch);
    }
    let repair_pos = seen
        .iter()
        .position(|h| h == &to_s(&root))
        .expect("root repair reported");
    let noise_pos = seen
        .iter()
        .position(|h| h == &to_s(&noise))
        .expect("queued noise reported");
    assert!(
        repair_pos < noise_pos,
        "overdue repair must run before queued ordinary writes: {seen:?}"
    );
    let file = nested.join("after_repair.json");
    crate::folder_watch::write_until_seen(
        |touch| fs::write(&file, touch.to_string()).unwrap(),
        || hits_rx.try_iter().flatten().any(|hit| hit == to_s(&file)),
        "nested write delivered after overdue repair",
    );
}

#[cfg(not(windows))]
fn inotify_masks(folder: &Path) -> Vec<u32> {
    use std::os::unix::fs::MetadataExt;
    let inode = format!(" ino:{:x} ", fs::metadata(folder).unwrap().ino());
    fs::read_dir("/proc/self/fdinfo")
        .unwrap()
        .flatten()
        .filter_map(|fd| fs::read_to_string(fd.path()).ok())
        .flat_map(|info| {
            info.lines()
                .filter(|line| line.starts_with("inotify ") && line.contains(&inode))
                .filter_map(|line| {
                    line.split_once(" mask:")?
                        .1
                        .split(' ')
                        .next()
                        .map(str::to_owned)
                })
                .collect::<Vec<_>>()
        })
        .map(|mask| u32::from_str_radix(&mask, 16).unwrap())
        .collect()
}

#[cfg(not(windows))]
#[test]
fn a_shallow_watch_keeps_the_ancestors_of_a_deeper_root() {
    let (dir, _) = tmp_sub("a/b/c/d");
    let top = fs::canonicalize(dir.path()).unwrap().join("a");
    let leaf = top.join("b/c/d");
    let (_watcher, rx) = changed_paths_channel(&[top.join("missing"), leaf.clone()]);
    let traffic =
        (inotify::WatchMask::OPEN | inotify::WatchMask::MODIFY | inotify::WatchMask::CLOSE_WRITE)
            .bits();
    for ancestor in [top.clone(), top.join("b"), top.join("b/c")] {
        let masks = inotify_masks(&ancestor);
        assert!(
            !masks.is_empty() && masks.iter().all(|mask| mask & traffic == 0),
            "{} should ignore opens and writes: {masks:x?}",
            ancestor.display()
        );
    }
    assert!(
        inotify_masks(&leaf)
            .iter()
            .any(|mask| mask & traffic == traffic)
    );
    fs::write(top.join("sibling.json"), "{}").unwrap();
    fs::write(top.join("b/sibling.json"), "{}").unwrap();
    assert!(rx.recv_timeout(Duration::from_millis(250)).is_err());
    fs::rename(top.join("b/c"), top.join("b/c-old")).unwrap();
    mkdir(&leaf);
    let file = leaf.join("plugin.json");
    crate::folder_watch::write_until_seen(
        |touch| fs::write(&file, touch.to_string()).unwrap(),
        || rx.try_iter().flatten().any(|hit| hit == to_s(&file)),
        "write in the replaced leaf",
    );
}

#[cfg(not(windows))]
#[test]
fn an_ancestor_relay_stops_at_startup_and_while_events_keep_coming() {
    use super::platform::Ancestors;
    let _guard = WATCH_REBUILD_STRESS.lock();
    let wait = Duration::from_secs(10);
    let ended = Err(mpsc::RecvTimeoutError::Disconnected);
    let (dir, _) = tmp_sub("plugins");
    let top = dir.path().to_path_buf();
    let quiet = |path: PathBuf| streams::StreamWatch {
        path,
        mode: WatchMode::NonRecursive,
        is_root: false,
    };
    let missing = quiet(top.join("missing"));
    for _ in 0..64 {
        let (running, end) = mpsc::channel::<()>();
        let (relay, unwatched) =
            Ancestors::watch(vec![missing.clone(), quiet(top.clone())], move |_| {
                let _ = &running;
            });
        assert_eq!(unwatched, std::slice::from_ref(&missing));
        drop(relay.unwrap());
        assert_eq!(end.recv_timeout(wait), ended);
    }

    let (seen, events) = mpsc::channel();
    let churn = top.join("churn");
    let made = AtomicBool::new(false);
    let (relay, _) = Ancestors::watch(vec![quiet(top.clone())], move |_| {
        let _ = if made.fetch_xor(true, Ordering::Relaxed) {
            fs::remove_dir(&churn)
        } else {
            fs::create_dir(&churn)
        };
        let _ = seen.send(());
    });
    let relay = relay.unwrap();
    mkdir(top.join("first"));
    for _ in 0..8 {
        events.recv_timeout(wait).unwrap();
    }
    assert!(relay.live());
    drop(relay);
    let deadline = Instant::now() + wait;
    while events.recv_timeout(wait) != ended {
        assert!(Instant::now() < deadline, "the relay kept draining events");
    }
}

#[cfg(not(windows))]
#[test]
fn an_unwatched_ancestor_is_not_live_and_the_same_roots_repair_it() {
    let _guard = WATCH_REBUILD_STRESS.lock();
    let (dir, folder) = tmp_sub("config/plugins");
    let config = dir.path().join("config");
    let moved = dir.path().join("moved");
    let other = dir.path().join("themes");
    mkdir(&other);
    let roots = vec![Root::new(&folder), Root::new(&other)];
    fs::rename(&config, &moved).unwrap();
    let (tx, rx) = mpsc::channel();
    let watcher = FolderWatcher::new(Box::new(move |hits| {
        let _ = tx.send(hits);
    }));
    held_clock(&watcher);
    let register = || {
        FolderWatcher::set_roots(
            &watcher.shared,
            &mut watcher.shared.state.lock(),
            roots.clone(),
            false,
        );
    };
    register();
    {
        let state = watcher.shared.state.lock();
        assert_eq!(state.streams, std::slice::from_ref(&roots[1].stream));
        assert_eq!(state.gaps, 2, "both the ancestor and the root went away");
    }
    assert!(!watcher.watching());
    register();
    let marker = PathBuf::from("restart-marker");
    watcher.shared.state.lock().streams.push(marker.clone());
    register();
    assert!(watcher.shared.state.lock().streams.contains(&marker));
    fs::rename(&moved, &config).unwrap();
    let affected = [to_s(&folder)];
    expect_hit(&rx, &affected, "return of the missing ancestor");
    assert!(watcher.watching());
    assert!(!watcher.shared.state.lock().streams.contains(&marker));
    fs::rename(&config, &moved).unwrap();
    expect_hit(&rx, &affected, "rename of the repaired ancestor");
    drop(watcher);

    let (_dir, folder) = tmp_sub("plugins");
    let (watcher, _rx, roots) = watch_channel(&[folder]);
    watcher
        .shared
        .state
        .lock()
        .ancestors
        .as_ref()
        .unwrap()
        .fail();
    assert!(!watcher.watching());
    watcher.watch(roots);
    assert!(watcher.watching());
}

#[cfg(not(windows))]
#[test]
fn a_partial_watch_retries_no_sooner_than_the_rescan_gap() {
    let _guard = WATCH_REBUILD_STRESS.lock();
    let (dir, first) = tmp_sub("plugins");
    let broken = dir.path().join("themes");
    std::os::unix::fs::symlink(dir.path().join("nowhere"), &broken).unwrap();
    let watcher = FolderWatcher::new(Box::new(|_| {}));
    let offset = held_clock(&watcher);
    let paths = vec![first, broken];
    let start = watcher.shared.clock.now();
    let repair = || watcher.shared.state.lock().backoff.repair;
    watcher.watch_paths(paths.clone());
    assert!(!watcher.watching());
    assert_eq!(repair(), Some(start + Duration::from_secs(1)));
    let marker = PathBuf::from("restart-marker");
    let restarted = || {
        let mut state = watcher.shared.state.lock();
        let restarted = !state.streams.contains(&marker);
        state.streams.push(marker.clone());
        restarted
    };
    let overflow = || {
        noticed(&watcher.shared, Ok(rescan_event()));
        watcher.flush();
        restarted()
    };
    let ordinary_retry = || {
        watcher.watch_paths(paths.clone());
        watcher.flush();
        restarted()
    };
    restarted();
    assert!(overflow());
    assert!(!overflow());
    watcher.rearm();
    assert!(restarted());
    assert!(!overflow());
    *offset.lock() = Duration::from_secs(1);
    assert!(overflow());
    *offset.lock() = Duration::from_secs(3);
    assert!(ordinary_retry());
    assert_eq!(repair(), Some(start + Duration::from_secs(7)));
    *offset.lock() = Duration::from_millis(3001);
    assert!(!ordinary_retry());
    *offset.lock() = Duration::from_secs(7);
    watcher.flush();
    watcher.flush();
    assert!(restarted());
    assert_eq!(repair(), Some(start + Duration::from_secs(15)));
    watcher.stop();
    assert_eq!(repair(), None);
}

#[cfg(not(windows))]
#[test]
fn an_overlapping_missing_root_keeps_recursive_coverage_under_its_parent() {
    let (dir, _) = tmp_sub("a/b");
    let parent = fs::canonicalize(dir.path()).unwrap().join("a");
    let nested_dir = parent.join("b");
    let missing = nested_dir.join("missing");
    let (_watcher, rx) = changed_paths_channel(&[parent, missing]);
    let created_dir = nested_dir.join("new");
    mkdir(&created_dir);
    let created_s = to_s(&created_dir);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        assert!(!left.is_zero(), "timed out waiting for created directory");
        if rx
            .recv_timeout(left)
            .expect("channel closed")
            .iter()
            .any(|hit| hit == &created_s)
        {
            break;
        }
    }
    let deep_dir = created_dir.join("deep");
    mkdir(&deep_dir);
    let file = deep_dir.join("plugin.json");
    crate::folder_watch::write_until_seen(
        |touch| fs::write(&file, touch.to_string()).unwrap(),
        || rx.try_iter().flatten().any(|hit| hit == to_s(&file)),
        "write in new nested folder under overlapping root",
    );
}

#[test]
fn a_watcher_callback_flushes_other_watchers_after_their_delivery() {
    let wait = Duration::from_secs(5);
    let deliver = |w: &FolderWatcher| {
        let change = Delivery::Changes {
            hits: vec!["changed".into()],
            refresh: false,
            reopen: false,
            rescan: false,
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
    assert!(
        !watcher.shared.state.lock().roots[0].needs_refresh(&fs::canonicalize(&unrelated).unwrap())
    );
    noticed(&watcher.shared, Ok(created(&unrelated)));
    watcher.flush();
    assert!(rx.try_recv().is_err());

    mkdir(&actual);
    assert!(
        watcher.shared.state.lock().roots[0].needs_refresh(&fs::canonicalize(&ancestor).unwrap())
    );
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

#[cfg(not(windows))]
#[test]
fn linux_non_utf8_rescan_failed_root_and_reanchoring() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let _guard = WATCH_REBUILD_STRESS.lock();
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
    drop(watcher);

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
    drop(watcher);

    let (_dir, folder) = tmp_sub("plugins");
    let watched = to_s(&folder);
    let root = Root::new(watched.clone());
    fs::remove_dir(&folder).unwrap();
    let (tx, rx) = mpsc::channel();
    let watcher = FolderWatcher::new(Box::new(move |hits| {
        let _ = tx.send(hits);
    }));
    held_clock(&watcher);
    FolderWatcher::set_roots(
        &watcher.shared,
        &mut watcher.shared.state.lock(),
        vec![root.clone()],
        false,
    );
    assert!(watcher.shared.state.lock().ancestors.is_some());
    assert!(!inotify_masks(root.stream.parent().unwrap()).is_empty());
    assert!(!watcher.watching());
    mkdir(&folder);
    expect_hit(
        &rx,
        std::slice::from_ref(&watched),
        "the folder reappeared under its watched ancestor",
    );
    assert!(watcher.watching());
    watcher.watch(vec![watched]);
    assert!(watcher.watching());
    drop(watcher);

    let (dir, folder) = tmp_sub("config/addons/plugins");
    let (watcher, rx, roots) = watch_channel(std::slice::from_ref(&folder));
    fs::write(dir.path().join("unrelated.json"), "{}").unwrap();
    assert!(rx.recv_timeout(Duration::from_millis(250)).is_err());
    fs::rename(dir.path().join("config"), dir.path().join("config-old")).unwrap();
    expect_hit(&rx, &roots, "ancestor removal");
    mkdir(&folder);
    expect_hit(&rx, &roots, "leaf replacement");
    verify_live_write(&watcher, &rx, &roots, &folder, "replacement leaf write");
    drop(watcher);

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

#[test]
fn metadata_only_changes_never_wake_a_changed_paths_watcher() {
    let (_dir, folder) = tmp_sub("Ardia Sync");
    let folder = fs::canonicalize(folder).unwrap();
    let (watcher, rx) = changed_paths_channel(std::slice::from_ref(&folder));
    let file = folder.join("one.nns");
    for metadata in [
        notify::event::MetadataKind::Extended,
        notify::event::MetadataKind::WriteTime,
        notify::event::MetadataKind::Permissions,
        notify::event::MetadataKind::Any,
    ] {
        noticed(
            &watcher.shared,
            Ok(
                notify::Event::new(EventKind::Modify(ModifyKind::Metadata(metadata)))
                    .add_path(file.clone()),
            ),
        );
    }
    watcher.flush();
    let woke: Vec<String> = rx
        .try_iter()
        .flatten()
        .filter(|hit| *hit == to_s(&file))
        .collect();
    assert!(woke.is_empty(), "metadata-only changes woke sync: {woke:?}");
    noticed(
        &watcher.shared,
        Ok(notify::Event::new(EventKind::Modify(ModifyKind::Data(
            notify::event::DataChange::Any,
        )))
        .add_path(file.clone())),
    );
    watcher.flush();
    assert!(rx.try_iter().flatten().any(|hit| hit == to_s(&file)));
}

fn modified_without_detail(watcher: &FolderWatcher, path: &Path) {
    noticed(
        &watcher.shared,
        Ok(notify::Event::new(EventKind::Modify(ModifyKind::Any)).add_path(path.to_path_buf())),
    );
    watcher.flush();
}

fn woke_for(rx: &mpsc::Receiver<Vec<String>>, path: &Path) -> bool {
    rx.try_iter().flatten().any(|hit| hit == to_s(path))
}

#[test]
fn attribute_only_modifications_never_wake_a_changed_paths_watcher() {
    let (_dir, folder) = tmp_sub("Ardia Sync");
    let folder = fs::canonicalize(folder).unwrap();
    let file = folder.join("one.nns");
    fs::write(&file, b"first").unwrap();
    let (watcher, rx) = changed_paths_channel(std::slice::from_ref(&folder));
    modified_without_detail(&watcher, &file);
    assert!(woke_for(&rx, &file), "an unseen path must wake sync");
    let writable = fs::metadata(&file).unwrap().permissions();
    let mut read_only = writable.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&file, read_only).unwrap();
    for _ in 0..3 {
        modified_without_detail(&watcher, &file);
        modified_without_detail(&watcher, &folder);
    }
    assert!(!woke_for(&rx, &file), "an attribute-only change woke sync");
    fs::set_permissions(&file, writable).unwrap();
    fs::write(&file, b"second, longer write").unwrap();
    modified_without_detail(&watcher, &file);
    let deadline = Instant::now() + Duration::from_secs(5);
    let woke = std::iter::from_fn(|| {
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .ok()
    })
    .flatten()
    .any(|hit| hit == to_s(&file));
    assert!(woke, "a content write must wake sync");
}

#[test]
fn seen_content_reports_unchanged_only_for_a_repeated_identity() {
    let (_dir, folder) = tmp_sub("seen");
    let file = folder.join("one.nns");
    fs::write(&file, b"one").unwrap();
    let mut seen = super::content::SeenContent::default();
    let identity = || super::content::ContentIdentity::of(&file);
    assert!(!seen.unchanged(&file, identity()));
    assert!(seen.unchanged(&file, identity()));
    fs::write(&file, b"one two").unwrap();
    assert!(!seen.unchanged(&file, identity()));
    assert!(seen.unchanged(&file, identity()));
    seen.forget(&folder);
    assert!(!seen.unchanged(&file, identity()));
    fs::remove_file(&file).unwrap();
    assert!(!seen.unchanged(&file, identity()));
    assert!(!seen.unchanged(&file, identity()));
}
