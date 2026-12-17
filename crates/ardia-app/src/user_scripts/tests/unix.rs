use super::*;

fn hold_writer_lock(data_dir: &Path) -> std::fs::File {
    use std::os::fd::AsRawFd;
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(scripts_dir(data_dir).join(LOCK_FILE))
        .unwrap();
    assert_eq!(
        unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    lock
}

#[test]
fn linked_scripts_extension_manifest_and_script_parents_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    write_generation(outside.path(), 1, "outside");
    let outside_scripts = scripts_dir(outside.path());

    std::os::unix::fs::symlink(&outside_scripts, scripts_dir(dir.path())).unwrap();
    assert!(matches!(
        read_folder(dir.path()).state,
        FolderState::Invalid { ref error, .. } if error.contains("Scripts isn't a plain folder")
    ));
    assert_eq!(read_status(dir.path()), None);
    std::fs::remove_file(scripts_dir(dir.path())).unwrap();

    std::fs::create_dir_all(scripts_dir(dir.path())).unwrap();
    std::fs::write(scripts_dir(dir.path()).join(GENERATION_FILE), "1\n").unwrap();
    std::os::unix::fs::symlink(
        outside_scripts.join(EXTENSION_DIR),
        scripts_dir(dir.path()).join(EXTENSION_DIR),
    )
    .unwrap();
    assert!(matches!(
        read_folder(dir.path()).state,
        FolderState::Invalid { ref error, .. } if error.contains("extension isn't a plain folder")
    ));
    std::fs::remove_file(scripts_dir(dir.path()).join(EXTENSION_DIR)).unwrap();

    write_generation(dir.path(), 1, "inside");
    let ext = scripts_dir(dir.path()).join(EXTENSION_DIR);
    std::fs::remove_file(ext.join(MANIFEST_FILE)).unwrap();
    std::os::unix::fs::symlink(
        outside_scripts.join(EXTENSION_DIR).join(MANIFEST_FILE),
        ext.join(MANIFEST_FILE),
    )
    .unwrap();
    assert!(matches!(
        read_folder(dir.path()).state,
        FolderState::Invalid { ref error, .. } if error.contains("manifest.json is missing or isn't a plain file")
    ));

    std::fs::remove_file(ext.join(MANIFEST_FILE)).unwrap();
    write_generation(dir.path(), 2, "inside");
    let lib = outside.path().join("lib");
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::write(lib.join("a.js"), "secret").unwrap();
    std::os::unix::fs::symlink(&lib, ext.join("lib")).unwrap();
    let manifest = json!({
        "manifest_version": 3,
        "name": "n",
        "version": "1",
        "content_scripts": [{ "matches": ["<all_urls>"], "js": ["lib/a.js"] }]
    });
    std::fs::write(ext.join(MANIFEST_FILE), manifest.to_string()).unwrap();
    assert!(matches!(
        read_folder(dir.path()).state,
        FolderState::Invalid { ref error, .. } if error.contains("plain file, not a link")
    ));

    let tree = path_tree::Dir::open(&ext).unwrap();
    assert!(tree.sub("lib").is_err());
    assert!(tree.file(MANIFEST_FILE).is_ok());
    assert!(tree.file("C:x").is_err());
}

#[test]
fn the_path_tree_takes_a_real_shared_lock_that_a_writer_blocks() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(scripts_dir(dir.path())).unwrap();
    let tree = path_tree::Dir::open(&scripts_dir(dir.path())).unwrap();
    let reader = tree.lock_shared(LOCK_FILE).unwrap().expect("free");
    let second = tree.lock_shared(LOCK_FILE).unwrap().expect("shared");
    drop((reader, second));
    let writer = hold_writer_lock(dir.path());
    assert!(tree.lock_shared(LOCK_FILE).unwrap().is_none());
    drop(writer);
    assert!(tree.lock_shared(LOCK_FILE).unwrap().is_some());
    std::os::unix::fs::symlink(
        dir.path().join("elsewhere"),
        scripts_dir(dir.path()).join("linked.lock"),
    )
    .unwrap();
    assert!(tree.lock_shared("linked.lock").is_err());
}

#[test]
fn failures_retry_on_one_bound_then_wait_for_the_next_change() {
    use std::os::unix::fs::PermissionsExt;
    #[derive(Clone, Copy, Debug)]
    enum Fault {
        WriterLock,
        StatusWrite,
        ReadOnlyDataFolder,
        EngineDown,
    }
    for fault in [
        Fault::WriterLock,
        Fault::StatusWrite,
        Fault::ReadOnlyDataFolder,
        Fault::EngineDown,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        let rig = rig(&data, true);
        let engine_failures = serve_list(&rig, 0, false);
        let mut lock = None;
        match fault {
            Fault::ReadOnlyDataFolder => {
                std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o555)).unwrap();
            }
            _ => write_generation(&data, 1, "one"),
        }
        match fault {
            Fault::WriterLock => lock = Some(hold_writer_lock(&data)),
            Fault::StatusWrite => {
                std::fs::create_dir_all(scripts_dir(&data).join(STATUS_FILE)).unwrap();
            }
            Fault::EngineDown => engine_failures.store(usize::MAX, Ordering::SeqCst),
            Fault::ReadOnlyDataFolder => {}
        }
        let scripts = UserScripts::start_with_options(&rig.app, data.clone(), FAST);
        pump_until(&rig.app, "retries to run out", || {
            let inner = scripts.shared.inner.lock();
            !inner.in_pass && inner.retry_at.is_none() && inner.attempts > RETRIES
        });
        let spent = passes(&scripts);
        assert!(spent <= u64::from(RETRIES) + 2, "{fault:?}: {spent}");
        pump_for(&rig.app, Duration::from_millis(100));
        assert_eq!(passes(&scripts), spent, "{fault:?} waits for a change");
        let installed = usize::from(matches!(fault, Fault::StatusWrite));
        assert_eq!(rig.installs.load(Ordering::SeqCst), installed, "{fault:?}");
        match fault {
            Fault::WriterLock => drop(lock.take()),
            Fault::StatusWrite => {
                std::fs::remove_dir(scripts_dir(&data).join(STATUS_FILE)).unwrap();
            }
            Fault::ReadOnlyDataFolder => {
                std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o755)).unwrap();
                write_generation(&data, 1, "one");
            }
            Fault::EngineDown => engine_failures.store(0, Ordering::SeqCst),
        }
        scripts.notice();
        pump_until(&rig.app, "the change after the fault clears", || {
            profile_status(&rig, &data)["ok"] == json!(true)
        });
        scripts.stop();
    }
}

#[test]
fn a_scripts_folder_replaced_while_status_is_written_is_left_alone() {
    for after_lock in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), true);
        write_generation(dir.path(), 1, "one");
        let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
        let data = dir.path().to_path_buf();
        let fired = Arc::new(AtomicUsize::new(0));
        let hook = if after_lock {
            &scripts.shared.after_publish_lock
        } else {
            &scripts.shared.before_publish
        };
        {
            let fired = Arc::clone(&fired);
            *hook.lock() = Some(Arc::new(move || {
                if fired.fetch_add(1, Ordering::SeqCst) == 0 {
                    std::fs::rename(scripts_dir(&data), data.join("Scripts-old")).unwrap();
                    write_generation(&data, 2, "two");
                }
            }));
        }
        pump_until(&rig.app, "generation 2 in the new folder", || {
            status_generation(dir.path()) == Some(2)
        });
        assert!(
            std::fs::symlink_metadata(dir.path().join("Scripts-old").join(STATUS_FILE)).is_err(),
            "after_lock {after_lock}"
        );
        scripts.stop();
    }
}
