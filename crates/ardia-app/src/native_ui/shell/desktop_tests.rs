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
    use crate::native_ui::shell::{GIO_TIMEOUT, REVEAL_TIMEOUT};
    use futures::executor::block_on;
    use std::time::{Duration, Instant};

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
        let shown = os::reveal_with(&item, bus.address.parse(), |_| false);
        assert!(block_on(shown));
        let (uris, startup_id) = rx.try_recv().expect("ShowItems");
        let folder = super::super::freedesktop::file_uri(dir.path().as_os_str().as_encoded_bytes());
        assert_eq!(
            uris,
            [format!("{folder}/a%20%231%2C%20caf%C3%A9%2050%25.txt")]
        );
        assert!(startup_id.is_empty());

        drop(os::reveal_with(&item, bus.address.parse(), |_| false));
        let detached = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("ShowItems without a waiter");
        assert_eq!(detached, (uris, startup_id));

        let refused = dir.path().join("refused");
        std::fs::write(&refused, "x").expect("item");
        let shown = os::reveal_with(&refused, bus.address.parse(), |_| false);
        assert!(!block_on(shown));
        let expected = dir.path().to_owned();
        let fallback = os::reveal_with(&refused, bus.address.parse(), move |folder| {
            assert_eq!(folder, expected);
            true
        });
        assert!(block_on(fallback));
    }

    #[test]
    fn portal_reveals_the_file_and_only_errors_fall_back_to_its_folder() {
        use oo7::zbus::{
            self,
            zvariant::{OwnedFd, OwnedObjectPath, OwnedValue},
        };
        use std::collections::HashMap;
        use std::io::Read;

        struct Portal(std::sync::Mutex<Option<futures::channel::oneshot::Sender<()>>>);

        #[zbus::interface(name = "org.freedesktop.portal.OpenURI", crate = "oo7::zbus")]
        impl Portal {
            async fn open_directory(
                &self,
                parent: &str,
                file: OwnedFd,
                options: HashMap<String, OwnedValue>,
                #[zbus(header)] header: zbus::message::Header<'_>,
                #[zbus(connection)] connection: &zbus::Connection,
            ) -> OwnedObjectPath {
                assert!(parent.is_empty());
                let mut file = std::fs::File::from(std::os::fd::OwnedFd::from(file));
                let mut status = [0];
                file.read_exact(&mut status).unwrap();
                let sender = header.sender().unwrap();
                let id = sender.trim_start_matches(':').replace('.', "_");
                let token = <&str>::try_from(&options["handle_token"]).unwrap();
                let path = format!("/org/freedesktop/portal/desktop/request/{id}/{token}");
                if status[0] == 3 {
                    self.0.lock().unwrap().take().unwrap().send(()).unwrap();
                    return path.try_into().unwrap();
                }
                connection
                    .emit_signal(
                        Some(sender.clone()),
                        path.as_str(),
                        "org.freedesktop.portal.Request",
                        "Response",
                        &(u32::from(status[0]), HashMap::<String, OwnedValue>::new()),
                    )
                    .await
                    .unwrap();
                path.try_into().unwrap()
            }
        }

        let bus = crate::platform::private_bus::PrivateBus::start();
        let connect = || zbus::connection::Builder::address(bus.address.as_str()).unwrap();
        let (stalled, deadline) = futures::channel::oneshot::channel();
        let portal = Portal(std::sync::Mutex::new(Some(stalled)));
        let _portal = async_io::block_on(
            connect()
                .serve_at("/org/freedesktop/portal/desktop", portal)
                .unwrap()
                .name("org.freedesktop.portal.Desktop")
                .unwrap()
                .build(),
        )
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let item = dir.path().join("a #1, café 50%.txt");
        for (status, shown) in [(0, true), (1, false), (2, true)] {
            std::fs::write(&item, [status]).unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            let result = os::reveal_with(&item, bus.address.parse(), move |folder| {
                tx.send(folder.to_owned()).unwrap();
                true
            });
            assert_eq!(block_on(result), shown);
            assert_eq!(
                rx.try_recv().ok().as_deref(),
                (status == 2).then_some(dir.path())
            );
        }
        std::fs::write(&item, [3]).unwrap();
        async_io::block_on(async {
            let connection = connect().build().await.unwrap();
            assert!(
                os::portal_attempt(&item, &connection, deadline)
                    .await
                    .is_none()
            );
            assert!(connection.is_closed());
        });
    }

    #[test]
    fn without_a_bus_only_a_parent_directory_can_be_opened() {
        let dir = tempfile::tempdir().expect("dir");
        let item = dir.path().join("file.txt");
        std::fs::write(&item, "x").expect("item");
        for gio in [None, Some("exit 4"), Some("exit 0")] {
            for xdg in [None, Some("exit 4"), Some("exit 0")] {
                let offline = Err(oo7::zbus::Error::Failure("offline".into()));
                let expected = dir.path().to_owned();
                let (tx, rx) = std::sync::mpsc::channel();
                let shown = os::reveal_with(&item, offline, move |folder| {
                    assert_eq!(folder, expected);
                    os::open_folder_with(
                        folder,
                        |_, _| gio.and_then(folder_opener),
                        |_| {
                            tx.send(()).unwrap();
                            xdg.and_then(folder_opener)
                        },
                        GIO_TIMEOUT,
                        Instant::now() + REVEAL_TIMEOUT,
                    )
                });
                assert_eq!(
                    block_on(shown),
                    gio == Some("exit 0") || xdg == Some("exit 0")
                );
                assert_eq!(rx.try_recv().is_ok(), gio != Some("exit 0"));
            }
        }
        let offline = Err(oo7::zbus::Error::Failure("offline".into()));
        let shown = os::reveal_with(&item.join("missing"), offline, |_| true);
        assert!(!block_on(shown));
    }

    #[test]
    fn a_busy_opener_cannot_retry_after_expiration() {
        use std::io::ErrorKind;
        let expired = std::cell::Cell::new(false);
        let result = os::start_opener(
            || expired.get(),
            || {
                assert!(!expired.replace(true));
                Err(ErrorKind::ExecutableFileBusy.into())
            },
        );
        assert_eq!(result.unwrap_err().kind(), ErrorKind::TimedOut);
    }

    #[test]
    fn a_stalled_gio_is_reaped_before_xdg_and_expired_requests_launch_nothing() {
        let folder = std::path::Path::new("/");
        let mut child = std::process::Command::new("/bin/cat")
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let _input = child.stdin.take().unwrap();
        let pid = child.id() as libc::pid_t;
        assert!(os::open_folder_with(
            folder,
            |_, deadline| {
                assert!(deadline <= Instant::now());
                Some(child)
            },
            |_| {
                assert_eq!(
                    unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) },
                    -1
                );
                folder_opener("exit 0")
            },
            Duration::ZERO,
            Instant::now() + REVEAL_TIMEOUT
        ));
        assert!(!os::open_folder_with(
            folder,
            |_, _| panic!("late gio"),
            |_| panic!("late xdg"),
            GIO_TIMEOUT,
            Instant::now()
        ));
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
