use super::FolderWatcher;
use super::paths::{ITEM_INODE_META_MOD, ITEM_XATTR_MOD, Root, hit_paths, hits, metadata_only};
use super::streams::{self, StreamWatch, WatchMode};
use super::test_backend as platform;
use super::touches;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

pub(super) const EVENT_CEILING: Duration = Duration::from_secs(90);

pub(crate) fn write_until_seen(
    mut write: impl FnMut(u64),
    mut seen: impl FnMut() -> bool,
    what: &str,
) {
    let started = std::time::Instant::now();
    let mut next_write = started;
    for touch in 0u64.. {
        if seen() {
            return;
        }
        assert!(
            started.elapsed() < EVENT_CEILING,
            "{what} within {EVENT_CEILING:?}"
        );
        if std::time::Instant::now() >= next_write {
            write(touch);
            next_write = std::time::Instant::now() + std::time::Duration::from_millis(250);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

pub(super) fn mkdir(path: impl AsRef<Path>) {
    fs::create_dir_all(path).unwrap();
}

pub(super) fn tmp_sub(rel: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(rel);
    mkdir(&path);
    (dir, path)
}

fn drain(rx: &mpsc::Receiver<Vec<String>>) {
    while rx.try_recv().is_ok() {}
}

pub(super) fn channel_watcher(
    watched: &Path,
) -> (FolderWatcher, mpsc::Receiver<Vec<String>>, String) {
    let (tx, rx) = mpsc::channel();
    let tx = parking_lot::Mutex::new(tx);
    let watcher = FolderWatcher::new(Box::new(move |paths| {
        let _ = tx.lock().send(paths);
    }));
    (watcher, rx, watched.to_str().unwrap().to_owned())
}

pub(super) fn watch_single(watched: &Path) -> (FolderWatcher, mpsc::Receiver<Vec<String>>, String) {
    let (watcher, rx, path) = channel_watcher(watched);
    watcher.watch(vec![path.clone()]);
    assert!(watcher.watching());
    (watcher, rx, path)
}

pub(super) fn expect_watched(rx: &mpsc::Receiver<Vec<String>>, watched: &str, what: &str) {
    assert_eq!(
        rx.recv_timeout(EVENT_CEILING).expect(what),
        vec![watched.to_owned()]
    );
}

#[cfg(windows)]
#[test]
fn trailing_separators_preserve_windows_drive_roots() {
    use super::paths::trimmed;

    for (path, expected) in [
        (r"C:\", r"C:\"),
        (r"C:\\", r"C:\"),
        ("C:/", "C:/"),
        (r"\\?\C:\", r"\\?\C:\"),
        (r"C:\plugins\\", r"C:\plugins"),
        ("C:", "C:"),
    ] {
        assert_eq!(trimmed(path), expected);
    }
    assert!(touches(r"C:\plugins\idea.json", trimmed(r"C:\")));
    assert!(touches(trimmed(r"\\?\C:\"), r"\\?\C:\plugins"));
    assert!(!touches(r"D:\plugins", trimmed(r"C:\")));
}

#[test]
fn metadata_only_events_never_report_a_changed_path() {
    const ITEM_CREATED: u32 = 0x0000_0100;
    const ITEM_REMOVED: u32 = 0x0000_0200;
    const ITEM_RENAMED: u32 = 0x0000_0800;
    const ITEM_MODIFIED: u32 = 0x0000_1000;
    const ITEM_FINDER_INFO_MOD: u32 = 0x0000_2000;
    const ITEM_CHANGE_OWNER: u32 = 0x0000_4000;
    const ITEM_IS_FILE: u32 = 0x0001_0000;
    const ITEM_IS_DIR: u32 = 0x0002_0000;
    const OWN_EVENT: u32 = 0x0008_0000;
    for flags in [
        ITEM_XATTR_MOD | ITEM_IS_FILE,
        ITEM_INODE_META_MOD | ITEM_IS_DIR,
        ITEM_FINDER_INFO_MOD | ITEM_CHANGE_OWNER | ITEM_IS_FILE | OWN_EVENT,
        ITEM_XATTR_MOD | ITEM_INODE_META_MOD,
    ] {
        assert!(metadata_only(flags), "{flags:#x} is metadata only");
    }
    for flags in [
        0,
        ITEM_IS_FILE,
        ITEM_CREATED | ITEM_XATTR_MOD | ITEM_IS_FILE,
        ITEM_REMOVED | ITEM_INODE_META_MOD | ITEM_IS_FILE,
        ITEM_RENAMED | ITEM_XATTR_MOD | ITEM_IS_FILE,
        ITEM_MODIFIED | ITEM_XATTR_MOD | ITEM_IS_FILE,
        super::paths::MUST_SCAN_SUB_DIRS | ITEM_XATTR_MOD,
        super::paths::ROOT_CHANGED | ITEM_INODE_META_MOD,
    ] {
        assert!(!metadata_only(flags), "{flags:#x} changes content");
    }
    let roots = vec![Root {
        watched: "/w/sync".into(),
        real: "/r/sync".into(),
        stream: "/r/sync".into(),
    }];
    let file = PathBuf::from("/r/sync/chain/scope/one.nns");
    let scope = PathBuf::from("/r/sync/chain/scope");
    assert!(
        hit_paths(
            &roots,
            &[
                (file.clone(), ITEM_XATTR_MOD | ITEM_IS_FILE),
                (
                    scope.clone(),
                    ITEM_INODE_META_MOD | ITEM_XATTR_MOD | ITEM_IS_DIR
                ),
            ]
        )
        .is_empty()
    );
    assert_eq!(
        hit_paths(
            &roots,
            &[
                (scope, ITEM_XATTR_MOD | ITEM_IS_DIR),
                (file.clone(), ITEM_MODIFIED | ITEM_XATTR_MOD | ITEM_IS_FILE),
            ]
        ),
        vec![file]
    );
}

#[test]
fn path_matching_and_non_utf8_and_missing_roots() {
    for (changed, root, expected) in [
        ("/a/b", "/a/b", true),
        ("/a/b/c.webloc", "/a/b", true),
        ("/a", "/a/b", true),
        ("/a/bc", "/a/b", false),
        ("/a/b", "/a/bc", false),
    ] {
        assert_eq!(touches(changed, root), expected);
    }
    let roots = vec![Root {
        watched: "/w/x".into(),
        real: "/r/x".into(),
        stream: "/r/x".into(),
    }];
    assert_eq!(
        hits(&roots, &[("/r/x/one".into(), 0)]),
        vec![PathBuf::from("/w/x")]
    );
    assert!(hits(&roots, &[("/r/y".into(), 0)]).is_empty());

    #[cfg(unix)]
    {
        use super::paths::{MUST_SCAN_SUB_DIRS, ROOT_CHANGED, stream_paths};
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let dir = tempfile::tempdir().unwrap();
        let root = Root::new(dir.path().join(OsStr::from_bytes(b"config-\xff")));
        let beside = root.stream.join(OsStr::from_bytes(b"config-\xfe"));
        let single = std::slice::from_ref(&root);
        assert!(hits(single, &[(beside, 0)]).is_empty());
        assert_eq!(
            hits(single, &[(root.real.join("host.json"), 0)]),
            vec![root.watched.clone()]
        );

        let missing = dir.path().join("config/plugins");
        let root = Root::new(missing.to_str().unwrap().to_owned());
        let single = std::slice::from_ref(&root);
        let hit = |ev: &[(PathBuf, u32)]| hits(single, ev);
        assert_eq!(root.stream, dir.path().canonicalize().unwrap());
        assert_eq!(root.real, root.stream.join("config/plugins"));
        assert_eq!(stream_paths(&[root.clone(), root.clone()]).len(), 1);
        assert!(hit(&[(root.stream.join("session.json"), 0)]).is_empty());
        assert!(hit(&[(root.stream.clone(), 0), (root.stream.join("config"), 0)]).is_empty());
        for event in [
            (root.stream.clone(), MUST_SCAN_SUB_DIRS),
            (root.stream.clone(), ROOT_CHANGED),
            (root.real.join("agent-inbox/plugin.json"), 0),
        ] {
            assert_eq!(hit(&[event]), vec![missing.clone()]);
        }
        mkdir(&missing);
        assert_eq!(hit(&[(root.stream.clone(), 0)]), vec![missing]);
    }
}

#[test]
fn writing_into_a_watched_folder_reports_that_folder() {
    let (_dir, folder) = tmp_sub("Shared");
    let (watcher, rx, watched) = channel_watcher(&folder);
    let got = platform::watch_and_write(&watcher, &folder.join("a.webloc"), &watched, &rx);
    assert_eq!(got, vec![watched.clone()]);
    watcher.watch(vec![watched]);
    assert!(watcher.watching());
    watcher.stop();
    assert!(!watcher.watching());
    drain(&rx);
    fs::write(folder.join("b.webloc"), "y").unwrap();
    assert!(rx.recv_timeout(Duration::from_millis(800)).is_err());
}

#[cfg(unix)]
#[test]
fn renaming_or_symlinking_a_watched_ancestor_reanchors_before_the_leaf_appears() {
    let (dir, parent) = tmp_sub("config");
    let missing = parent.join("plugins");
    let (_watcher, rx, watched) = watch_single(&missing);
    fs::rename(&parent, dir.path().join("config-old")).unwrap();
    expect_watched(&rx, &watched, "root event");
    drain(&rx);
    mkdir(missing.join("demo"));
    expect_watched(&rx, &watched, "leaf event");

    let (dir, base) = tmp_sub("base");
    let elsewhere = dir.path().join("elsewhere");
    mkdir(&elsewhere);
    let (_watcher, rx, watched) = watch_single(&base.join("config/plugins"));
    std::os::unix::fs::symlink(&elsewhere, base.join("config")).unwrap();
    platform::symlink_created(&rx, &watched);
    drain(&rx);
    mkdir(elsewhere.join("plugins/demo"));
    expect_watched(&rx, &watched, "leaf event through symlink");
}

#[test]
fn writes_beside_a_missing_folder_are_ignored_until_it_appears() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("plugins");
    let (_watcher, rx, watched) = watch_single(&missing);
    std::thread::sleep(Duration::from_millis(300));
    for n in 0..5 {
        fs::write(dir.path().join(format!("session-{n}.json")), "{}").unwrap();
    }
    assert!(rx.recv_timeout(Duration::from_millis(1200)).is_err());
    mkdir(missing.join("demo"));
    expect_watched(&rx, &watched, "no event");
}

#[test]
fn missing_nested_target_watches_ancestor_nonrecursively_and_steps_down() {
    let (dir, sibling) = tmp_sub(".config/other-app/deep/cache");
    let config = fs::canonicalize(dir.path().join(".config")).unwrap();
    let sibling_canon = fs::canonicalize(&sibling).unwrap();
    let target = dir
        .path()
        .join(".config/google-chrome/NativeMessagingHosts");

    let root = Root::new(&target);
    assert_eq!(root.stream, config);
    assert_ne!(root.stream, root.real);
    assert_eq!(
        streams::stream_mode(std::slice::from_ref(&root), &root.stream),
        WatchMode::NonRecursive
    );
    let plan = streams::watches(std::slice::from_ref(&root));
    assert!(plan.iter().all(|w| w.mode == WatchMode::NonRecursive));
    assert!(plan.contains(&StreamWatch {
        path: config.clone(),
        mode: WatchMode::NonRecursive,
        is_root: true,
    }));
    assert!(!plan.iter().any(|w| sibling_canon.starts_with(&w.path)
        && w.path != config
        && w.path.starts_with(&config)));
    assert!(
        !plan
            .iter()
            .any(|w| w.path.starts_with(config.join("other-app")))
    );

    let chromium = dir.path().join(".config/chromium/NativeMessagingHosts");
    mkdir(&chromium);
    let chromium_canon = fs::canonicalize(&chromium).unwrap();
    let mixed = streams::watches(&[Root::new(&chromium), root]);
    assert!(mixed.contains(&StreamWatch {
        path: chromium_canon.clone(),
        mode: WatchMode::Recursive,
        is_root: true,
    }));
    assert!(mixed.contains(&StreamWatch {
        path: config.clone(),
        mode: WatchMode::NonRecursive,
        is_root: true,
    }));
    assert_eq!(
        mixed
            .iter()
            .filter(|w| w.mode == WatchMode::Recursive)
            .map(|w| w.path.clone())
            .collect::<Vec<_>>(),
        vec![chromium_canon]
    );
    assert!(
        !mixed
            .iter()
            .any(|w| w.path.starts_with(config.join("other-app")))
    );

    let chrome = dir.path().join(".config/google-chrome");
    mkdir(chrome.join("Default/Cache"));
    let chrome_canon = fs::canonicalize(&chrome).unwrap();
    let stepped = Root::new(&target);
    assert_eq!(stepped.stream, chrome_canon);
    assert_ne!(stepped.stream, stepped.real);
    let step_plan = streams::watches(std::slice::from_ref(&stepped));
    assert!(step_plan.iter().all(|w| w.mode == WatchMode::NonRecursive));
    assert!(step_plan.contains(&StreamWatch {
        path: chrome_canon.clone(),
        mode: WatchMode::NonRecursive,
        is_root: true,
    }));
    assert!(step_plan.contains(&StreamWatch {
        path: config.clone(),
        mode: WatchMode::NonRecursive,
        is_root: false,
    }));
    assert!(
        !step_plan
            .iter()
            .any(|w| w.path.starts_with(chrome_canon.join("Default")))
    );

    mkdir(&target);
    let target_canon = fs::canonicalize(&target).unwrap();
    let ready = Root::new(&target);
    assert_eq!(ready.stream, ready.real);
    assert_eq!(ready.stream, target_canon);
    let ready_plan = streams::watches(std::slice::from_ref(&ready));
    assert_eq!(
        ready_plan
            .iter()
            .filter(|w| w.mode == WatchMode::Recursive)
            .map(|w| w.path.clone())
            .collect::<Vec<_>>(),
        vec![target_canon]
    );
    assert!(ready_plan.contains(&StreamWatch {
        path: chrome_canon,
        mode: WatchMode::NonRecursive,
        is_root: false,
    }));
    assert!(ready_plan.contains(&StreamWatch {
        path: config,
        mode: WatchMode::NonRecursive,
        is_root: false,
    }));
}

#[test]
fn case_insensitive_missing_child_matches_only_next_segment() {
    let (dir, _) = tmp_sub(".config");
    let target = dir
        .path()
        .join(".config/google-chrome/NativeMessagingHosts");
    let root = Root::new(&target);
    assert!(root.matches_missing_child_case_insensitive(&root.stream.join("Google-Chrome")));
    assert!(root.matches_missing_child_case_insensitive(&root.stream.join("google-chrome")));
    assert!(!root.matches_missing_child_case_insensitive(&root.stream.join("google-chrome-beta")));
    assert!(!root.matches_missing_child_case_insensitive(&root.stream.join("unrelated.tmp")));
    assert!(!root.matches_missing_child_case_insensitive(
        &root.stream.join("Google-Chrome/NativeMessagingHosts")
    ));
    mkdir(&target);
    let existing = Root::new(&target);
    assert!(!existing.matches_missing_child_case_insensitive(&root.stream.join("Google-Chrome")));
}

#[test]
fn nested_missing_target_ignores_sibling_subdirs_and_delivers_after_step_down() {
    let (dir, sibling) = tmp_sub(".config/other-app/deep/cache");
    let chrome = dir.path().join(".config/google-chrome");
    let target = chrome.join("NativeMessagingHosts");
    let (_watcher, rx, watched) = watch_single(&target);
    std::thread::sleep(Duration::from_millis(300));
    for n in 0..5 {
        fs::write(sibling.join(format!("noise-{n}.json")), "{}").unwrap();
    }
    assert!(rx.recv_timeout(Duration::from_millis(800)).is_err());

    mkdir(&chrome);
    platform::intermediate_created(&rx, &watched);
    drain(&rx);

    mkdir(&target);
    expect_watched(&rx, &watched, "target folder appeared");
    drain(&rx);

    let manifest = target.join("com.example.host.json");
    write_until_seen(
        |touch| fs::write(&manifest, format!("{{\"n\":{touch}}}")).unwrap(),
        || rx.try_iter().any(|batch| batch == vec![watched.clone()]),
        "manifest write inside stepped-down target",
    );
}
