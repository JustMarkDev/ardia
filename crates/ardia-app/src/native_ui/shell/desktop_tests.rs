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

    #[test]
    fn revealing_without_any_helper_installed_reports_failure() {
        let dir = tempfile::tempdir().expect("dir");
        let item = dir.path().join("shown.txt");
        std::fs::write(&item, "x").expect("item");
        assert!(!os::reveal_with(&item, |_| false));
        assert!(!os::reveal_with(&dir.path().join("gone"), |_| false));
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
