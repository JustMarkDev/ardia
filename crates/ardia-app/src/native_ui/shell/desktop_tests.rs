#[cfg(windows)]
mod windows {
    use super::super::recycle;

    #[test]
    fn a_windows_delete_that_would_not_reach_the_recycle_bin_is_refused() {
        use recycle::recycles;
        assert!(recycles(0x80));
        assert!(!recycles(0));
        assert!(!recycles(0x40));
    }

    #[test]
    fn a_windows_trash_either_moves_the_file_or_leaves_it_whole() {
        let dir = tempfile::tempdir().expect("dir");
        let item = std::fs::canonicalize(dir.path())
            .expect("real")
            .join("draft.txt");
        std::fs::write(&item, b"keep me").expect("item");
        let trashed = crate::native_ui::shell::move_to_trash(&item.to_string_lossy());
        if trashed.moved() {
            assert!(!item.exists());
        } else {
            assert_eq!(std::fs::read(&item).expect("still there"), b"keep me");
        }
    }

    #[test]
    fn a_failed_com_start_never_leaves_an_apartment_it_never_entered() {
        let left = || recycle::LEFT.with(std::cell::Cell::get);
        let before = left();
        let refused = windows_core::HRESULT(0x8001_0106_u32 as i32);
        assert!(recycle::Apartment::admit(refused).is_none());
        assert_eq!(left(), before);
    }
}

#[cfg(unix)]
mod unix {
    use super::super::{Trashed, os};
    use futures::executor::block_on;

    fn folder_opener(exit: &str) -> Option<std::process::Child> {
        Some(
            std::process::Command::new("/bin/sh")
                .args(["-c", exit])
                .spawn()
                .unwrap(),
        )
    }

    #[test]
    fn a_file_manager_can_select_one_item_without_any_command_line_helper() {
        use oo7::zbus;

        struct Manager(std::sync::mpsc::Sender<(Vec<String>, String)>);

        #[zbus::interface(name = "org.freedesktop.FileManager1", crate = "oo7::zbus")]
        impl Manager {
            fn show_items(&self, uris: Vec<String>, startup_id: String) -> zbus::fdo::Result<()> {
                if uris.iter().any(|uri| uri.ends_with("/refused")) {
                    return Err(zbus::fdo::Error::Failed("refused".into()));
                }
                self.0.send((uris, startup_id)).unwrap();
                Ok(())
            }
        }

        let bus = crate::platform::private_bus::PrivateBus::start();
        let connect = || zbus::connection::Builder::address(bus.address.as_str()).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let _manager = async_io::block_on(
            connect()
                .serve_at("/org/freedesktop/FileManager1", Manager(tx))
                .unwrap()
                .name("org.freedesktop.FileManager1")
                .unwrap()
                .build(),
        )
        .unwrap();
        let dir = tempfile::tempdir().expect("dir");
        let item = dir.path().join("a #1, café 50%.txt");
        std::fs::write(&item, "x").expect("item");
        let shown = os::reveal_with(&item, connect().build(), |_| None);
        assert!(block_on(shown));
        let (uris, startup_id) = rx.try_recv().expect("ShowItems");
        let folder = super::super::freedesktop::file_uri(dir.path().as_os_str().as_encoded_bytes());
        assert_eq!(
            uris,
            [format!("{folder}/a%20%231%2C%20caf%C3%A9%2050%25.txt")]
        );
        assert!(startup_id.is_empty());

        drop(os::reveal_with(&item, connect().build(), |_| None));
        let detached = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("ShowItems without a waiter");
        assert_eq!(detached, (uris, startup_id));

        let refused = dir.path().join("refused");
        std::fs::write(&refused, "x").expect("item");
        let shown = os::reveal_with(&refused, connect().build(), |_| None);
        assert!(!block_on(shown));
        let expected = dir.path().to_owned();
        let fallback = os::reveal_with(&refused, connect().build(), move |folder| {
            assert_eq!(folder, expected);
            folder_opener("exit 0")
        });
        assert!(block_on(fallback));
    }

    #[test]
    fn without_a_bus_only_a_parent_directory_can_be_opened() {
        let dir = tempfile::tempdir().expect("dir");
        let item = dir.path().join("file.txt");
        std::fs::write(&item, "x").expect("item");
        for (exit, opened) in [("exit 4", false), ("exit 0", true)] {
            let offline = std::future::ready(Err(oo7::zbus::Error::Failure("offline".into())));
            let expected = dir.path().to_owned();
            let shown = os::reveal_with(&item, offline, move |folder| {
                assert_eq!(folder, expected);
                folder_opener(exit)
            });
            assert_eq!(block_on(shown), opened);
        }
        let offline = std::future::ready(Err(oo7::zbus::Error::Failure("offline".into())));
        let shown = os::reveal_with(&item.join("missing"), offline, |_| folder_opener("exit 0"));
        assert!(!block_on(shown));
    }

    #[test]
    fn an_unsafe_trash_ends_the_move_without_handing_it_to_gio() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("dir");
        let item = dir.path().join("notes.txt");
        std::fs::write(&item, "mine").expect("item");
        let trash = dir.path().join("Trash");
        std::fs::create_dir_all(trash.join("files")).expect("files");
        std::fs::create_dir_all(trash.join("info")).expect("info");
        std::fs::set_permissions(&trash, std::fs::Permissions::from_mode(0o777)).expect("open");
        let moved = os::trash_with(&item, Some(trash), "d", |_, _| {
            panic!("gio must not run against a Trash Ardia refused")
        });
        assert_eq!(moved, Trashed::NotMoved);
        assert_eq!(std::fs::read_to_string(&item).expect("kept"), "mine");
        let elsewhere = os::trash_with(&item, None, "d", |_, _| Trashed::NotMoved);
        assert_eq!(elsewhere, Trashed::NotMoved);
    }

    #[test]
    fn a_gio_trash_ardia_cant_find_again_is_moved_to_an_unknown_place() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;
        assert_eq!(os::gio_landing(None), Trashed::Moved { landed: None });
        let raw = std::path::PathBuf::from(OsString::from_vec(b"/t/files/\xff".to_vec()));
        assert_eq!(
            os::gio_landing(Some(raw.clone())),
            Trashed::Moved { landed: Some(raw) }
        );
        assert_eq!(
            os::gio_landing(Some(std::path::PathBuf::from("/t/files/a"))),
            Trashed::Moved {
                landed: Some(std::path::PathBuf::from("/t/files/a"))
            }
        );
    }

    #[test]
    fn an_uncreatable_home_trash_allows_gio_fallback_and_tool_refuses_shared_path_dirs() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("dir");
        let root = std::fs::canonicalize(dir.path()).expect("root");
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).expect("root mode");
        let item = root.join("notes.txt");
        std::fs::write(&item, "mine").expect("item");
        let locked = root.join("not-a-dir");
        std::fs::write(&locked, b"file").expect("locked");
        let mut called_gio = false;
        let moved = os::trash_with(&item, Some(locked.join("Trash")), "d", |_, _| {
            called_gio = true;
            Trashed::NotMoved
        });
        assert_eq!(moved, Trashed::NotMoved);
        assert!(called_gio);

        let shared_parent = root.join("shared-parent");
        let nested_under_shared = shared_parent.join("bin");
        let private_bin = root.join("private-bin");
        std::fs::create_dir_all(&nested_under_shared).expect("shared");
        std::fs::create_dir(&private_bin).expect("private");
        let helper = "ardia-unique-helper-probe";
        for folder in [&nested_under_shared, &private_bin] {
            let file = folder.join(helper);
            std::fs::write(&file, "#!/bin/sh\n").expect("write");
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).expect("exec");
        }
        std::fs::set_permissions(&nested_under_shared, std::fs::Permissions::from_mode(0o700))
            .expect("nested mode");
        std::fs::set_permissions(&shared_parent, std::fs::Permissions::from_mode(0o777))
            .expect("shared parent mode");
        std::fs::set_permissions(&private_bin, std::fs::Permissions::from_mode(0o700))
            .expect("private mode");
        let path_env = std::env::join_paths([&nested_under_shared, &private_bin]).expect("join");
        assert_eq!(
            os::tool_in(helper, Some(&path_env), &root),
            Some(private_bin.join(helper))
        );
        let safe_env = os::safe_path_env_under(Some(&path_env), &root);
        let kept: Vec<_> = std::env::split_paths(&safe_env).collect();
        assert!(!kept.contains(&nested_under_shared));
        assert!(kept.contains(&private_bin));
        let shared_only = std::env::join_paths([&nested_under_shared]).expect("shared only");
        assert_eq!(
            os::tool_in(helper, Some(&shared_only), std::path::Path::new("/")),
            None
        );
    }
}
