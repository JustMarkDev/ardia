use super::*;

#[test]
fn a_chosen_bookmarks_file_is_read_without_waiting_and_within_its_limit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bookmarks.html");
    let fifo = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let (done, finished) = std::sync::mpsc::channel();
    let reading = path.clone();
    std::thread::spawn(move || {
        let _ = done.send(read_source(&ImportSource::BookmarksFile { path: reading }).is_err());
    });
    assert_eq!(
        finished.recv_timeout(std::time::Duration::from_secs(5)),
        Ok(true),
        "a FIFO is refused at once"
    );
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(read_source(&ImportSource::BookmarksFile { path: path.clone() }).is_err());
    std::fs::remove_dir(&path).unwrap();
    let big = std::fs::File::create(&path).unwrap();
    big.set_len(ardia_import_core::MAX_INPUT_BYTES as u64 + 1)
        .unwrap();
    let refused = read_source(&ImportSource::BookmarksFile { path }).unwrap_err();
    assert!(refused.contains("tooLarge"), "{refused}");
    let json = dir.path().join("Bookmarks.json");
    let fifo = std::ffi::CString::new(json.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send(read_source(&ImportSource::BookmarksFile { path: json }).is_err());
    });
    assert_eq!(
        finished.recv_timeout(std::time::Duration::from_secs(5)),
        Ok(true),
        "a FIFO chosen as a Chromium bookmarks file is refused at once"
    );
}

#[test]
fn profile_folders_outside_the_browser_folder_are_never_read() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("Chrome");
    let outside = home.path().join("outside");
    for dir in [root.join("Default"), outside.clone()] {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Preferences"), "{}").unwrap();
    }
    std::os::unix::fs::symlink(&outside, root.join("Profile 3")).unwrap();
    let mut cache = serde_json::Map::new();
    for (dir, name) in [
        ("../outside".to_owned(), "Up"),
        (outside.display().to_string(), "Absolute"),
        ("Default/../../outside".to_owned(), "Sneaky"),
        ("Default".to_owned(), "Me"),
    ] {
        cache.insert(dir, json!({ "name": name }));
    }
    let local_state = json!({ "profile": { "info_cache": cache } });
    std::fs::write(root.join("Local State"), local_state.to_string()).unwrap();
    let chrome = definition("chrome").unwrap();
    let found = chromium_profiles(chrome, &root);
    assert_eq!(
        found.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
        vec!["Default"]
    );
    if Platform::current().is_mac() {
        let firefox_root = home.path().join("Firefox");
        std::fs::create_dir_all(&firefox_root).unwrap();
        std::fs::write(outside.join("places.sqlite"), "").unwrap();
        std::fs::write(
            firefox_root.join("profiles.ini"),
            "[Profile0]\nName=Escape\nIsRelative=1\nPath=../outside\nDefault=1\n",
        )
        .unwrap();
        let firefox = definition("firefox").unwrap();
        assert!(firefox_profiles(firefox, &firefox_root).is_empty());
    }
}

#[test]
fn a_local_state_that_is_a_pipe_does_not_hold_discovery_up() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("Chrome");
    std::fs::create_dir_all(root.join("Default")).unwrap();
    std::fs::write(root.join("Default/Preferences"), "{}").unwrap();
    let pipe = std::ffi::CString::new(root.join("Local State").display().to_string()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
    let (done, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send(chromium_profiles(definition("chrome").unwrap(), &root).len());
    });
    let found = answer
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("a pipe doesn't hold discovery up");
    assert_eq!(found, 1);
}

#[test]
fn a_folder_macos_blocks_is_offered_with_full_disk_access() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let root = if Platform::current().is_mac() {
        home.path()
            .join("Library/Application Support/Google/Chrome")
    } else {
        home.path().join(".config/google-chrome")
    };
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("Local State"), "{}").unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o311)).unwrap();
    let found = detect_browsers_with(home.path(), &|_| false);
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
    let chrome = found
        .iter()
        .find(|b| b.id == "chrome")
        .expect("a blocked Chrome is still listed");
    assert!(chrome.needs_full_disk_access);
    assert!(chrome.profiles.is_empty());
    assert!(
        detect_browsers_with(home.path(), &|_| false)
            .iter()
            .all(|b| b.id != "chrome")
    );
}
