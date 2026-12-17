use std::ffi::OsString;
use std::path::PathBuf;

use super::freedesktop::{
    deletion_date, file_uri, home_trash, percent_encoded, trash_info, trash_name,
};

#[test]
fn a_trash_path_keeps_slashes_and_plain_letters_and_escapes_the_rest() {
    assert_eq!(
        percent_encoded(b"/home/a/My File.txt"),
        "/home/a/My%20File.txt"
    );
    assert_eq!(
        percent_encoded("/tmp/café#1%".as_bytes()),
        "/tmp/caf%C3%A9%231%25"
    );
    assert_eq!(percent_encoded(b"a-b_c.d~e"), "a-b_c.d~e");
    assert_eq!(file_uri(b"/x/a b"), "file:///x/a%20b");
}

#[test]
fn a_trash_info_names_where_the_item_came_from_and_when() {
    let date = deletion_date(2026, 3, 7, 9, 5, 1);
    assert_eq!(date, "2026-03-07T09:05:01");
    assert_eq!(
        trash_info(b"/home/a/b c", &date),
        "[Trash Info]\nPath=/home/a/b%20c\nDeletionDate=2026-03-07T09:05:01\n"
    );
}

#[test]
fn a_taken_trash_name_gets_a_number_before_its_extension() {
    assert_eq!(trash_name("report.pdf", 0), "report.pdf");
    assert_eq!(trash_name("report.pdf", 1), "report.2.pdf");
    assert_eq!(trash_name("archive.tar.gz", 2), "archive.tar.3.gz");
    assert_eq!(trash_name(".bashrc", 1), ".bashrc.2");
    assert_eq!(trash_name("README", 4), "README.5");
}

#[test]
fn the_home_trash_follows_xdg_data_home_then_home() {
    let absolute = if cfg!(windows) { r"C:\data" } else { "/data" };
    let home = if cfg!(windows) { r"C:\home" } else { "/home/a" };
    assert_eq!(
        home_trash(Some(OsString::from(absolute)), Some(OsString::from(home))),
        Some(PathBuf::from(absolute).join("Trash"))
    );
    assert_eq!(
        home_trash(Some(OsString::from("relative")), Some(OsString::from(home))),
        Some(PathBuf::from(home).join(".local/share").join("Trash"))
    );
    assert_eq!(home_trash(None, Some(OsString::from("relative"))), None);
    assert_eq!(home_trash(None, None), None);
}

#[test]
fn a_relative_path_is_never_opened_revealed_or_trashed() {
    assert!(!futures::executor::block_on(super::open_file_path(
        "relative/file.txt"
    )));
    assert!(!super::reveal_path("relative/file.txt"));
    assert_eq!(
        super::move_to_trash("relative/file.txt"),
        super::Trashed::NotMoved
    );
}

#[cfg(unix)]
mod freedesktop {
    use std::os::unix::fs::PermissionsExt;

    use super::super::freedesktop::{local_deletion_date, trash_into};

    #[test]
    fn the_deletion_date_is_local_seconds_without_a_zone() {
        let date = local_deletion_date();
        assert_eq!(date.len(), 19, "{date}");
        assert_eq!(&date[10..11], "T");
        assert!(date[..4].parse::<i32>().is_ok_and(|year| year >= 2024));
    }

    #[test]
    fn an_item_lands_in_files_with_its_info_beside_it() {
        let dir = tempfile::tempdir().expect("dir");
        let trash = dir.path().join("Trash");
        let item = dir.path().join("my report.pdf");
        std::fs::write(&item, b"pdf").expect("item");
        let landed = trash_into(&item, &trash, "2026-01-02T03:04:05").expect("moved to the trash");
        assert_eq!(landed, trash.join("files/my report.pdf"));
        assert!(!item.exists());
        assert_eq!(std::fs::read(&landed).expect("landed"), b"pdf");
        let info =
            std::fs::read_to_string(trash.join("info/my report.pdf.trashinfo")).expect("info");
        assert!(info.starts_with("[Trash Info]\nPath="));
        assert!(info.contains("my%20report.pdf\n"));
        assert!(info.ends_with("DeletionDate=2026-01-02T03:04:05\n"));
        for folder in ["files", "info"] {
            let mode = std::fs::metadata(trash.join(folder))
                .expect("folder")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o700, "{folder} is private");
        }
    }

    #[test]
    fn a_second_item_with_the_same_name_gets_its_own_slot() {
        let dir = tempfile::tempdir().expect("dir");
        let trash = dir.path().join("Trash");
        for (folder, body) in [("a", "first"), ("b", "second")] {
            let parent = dir.path().join(folder);
            std::fs::create_dir(&parent).expect("parent");
            std::fs::write(parent.join("notes.txt"), body).expect("item");
        }
        let first = trash_into(&dir.path().join("a/notes.txt"), &trash, "d").expect("first");
        std::fs::remove_file(trash.join("info/notes.txt.trashinfo")).expect("orphan");
        let second = trash_into(&dir.path().join("b/notes.txt"), &trash, "d").expect("second");
        assert_eq!(first, trash.join("files/notes.txt"));
        assert_eq!(second, trash.join("files/notes.2.txt"));
        assert_eq!(std::fs::read_to_string(first).expect("first"), "first");
        assert_eq!(std::fs::read_to_string(second).expect("second"), "second");
        assert!(!trash.join("info/notes.txt.trashinfo").exists());
        assert!(trash.join("info/notes.2.txt.trashinfo").exists());
    }

    #[test]
    fn a_trash_others_can_reach_or_a_linked_one_is_never_used() {
        let dir = tempfile::tempdir().expect("dir");
        let item = dir.path().join("notes.txt");
        std::fs::write(&item, "mine").expect("item");
        let open = dir.path().join("OpenTrash");
        std::fs::create_dir_all(open.join("files")).expect("files");
        std::fs::create_dir_all(open.join("info")).expect("info");
        for folder in [open.clone(), open.join("files"), open.join("info")] {
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700))
                .expect("private");
        }
        std::fs::set_permissions(open.join("files"), std::fs::Permissions::from_mode(0o755))
            .expect("readable by others");
        assert!(
            trash_into(&item, &open, "d") == Err(super::super::freedesktop::NotTrashed::Unsafe)
        );
        std::fs::set_permissions(open.join("files"), std::fs::Permissions::from_mode(0o700))
            .expect("private again");
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o750))
            .expect("group can enter");
        assert!(
            trash_into(&item, &open, "d") == Err(super::super::freedesktop::NotTrashed::Unsafe)
        );
        let real = dir.path().join("Elsewhere");
        std::fs::create_dir_all(&real).expect("real");
        let linked = dir.path().join("LinkedTrash");
        std::os::unix::fs::symlink(&real, &linked).expect("link");
        assert!(
            trash_into(&item, &linked, "d") == Err(super::super::freedesktop::NotTrashed::Unsafe)
        );
        let inner = dir.path().join("InnerLink");
        std::fs::create_dir(&inner).expect("trash");
        std::fs::set_permissions(&inner, std::fs::Permissions::from_mode(0o700)).expect("mode");
        std::os::unix::fs::symlink(&real, inner.join("files")).expect("files link");
        assert!(
            trash_into(&item, &inner, "d") == Err(super::super::freedesktop::NotTrashed::Unsafe)
        );
        assert_eq!(std::fs::read_to_string(&item).expect("kept"), "mine");
        assert!(std::fs::read_dir(&real).expect("real").next().is_none());
    }

    #[test]
    fn a_folder_moves_whole_and_a_missing_item_moves_nothing() {
        let dir = tempfile::tempdir().expect("dir");
        let trash = dir.path().join("Trash");
        let folder = dir.path().join("plugin-data");
        std::fs::create_dir_all(folder.join("inner")).expect("folder");
        std::fs::write(folder.join("inner/state.json"), "{}").expect("file");
        let landed = trash_into(&folder, &trash, "d").expect("moved");
        assert!(landed.join("inner/state.json").is_file());
        assert!(trash_into(&dir.path().join("gone"), &trash, "d").is_err());
        assert!(
            std::fs::read_dir(trash.join("info"))
                .expect("info")
                .flatten()
                .all(|entry| entry.file_name() == "plugin-data.trashinfo")
        );
    }

    #[test]
    fn a_trashed_item_is_found_again_by_its_identity_alone() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().expect("dir");
        let files = dir.path().join("files");
        std::fs::create_dir(&files).expect("files");
        std::fs::write(files.join("other.txt"), "other").expect("other");
        let landed = files.join("renamed by gio.txt");
        std::fs::write(&landed, "mine").expect("landed");
        let meta = std::fs::metadata(&landed).expect("meta");
        let missing = dir.path().join("missing");
        assert_eq!(
            super::super::freedesktop::find_landed(
                &[missing.clone(), files.clone()],
                meta.dev(),
                meta.ino()
            ),
            Some(landed)
        );
        assert_eq!(
            super::super::freedesktop::find_landed(
                &[missing, files],
                meta.dev(),
                meta.ino() + 1_000_000
            ),
            None
        );
    }
}

#[cfg(windows)]
mod windows {
    use crate::native_ui::shell;

    #[test]
    fn a_windows_delete_that_would_not_reach_the_recycle_bin_is_refused() {
        use shell::recycle::recycles;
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
        let trashed = shell::move_to_trash(&item.to_string_lossy());
        if trashed.moved() {
            assert!(!item.exists());
        } else {
            assert_eq!(std::fs::read(&item).expect("still there"), b"keep me");
        }
    }

    #[test]
    fn a_failed_com_start_never_leaves_an_apartment_it_never_entered() {
        let left = || shell::recycle::LEFT.with(std::cell::Cell::get);
        let before = left();
        let refused = windows_core::HRESULT(0x8001_0106_u32 as i32);
        assert!(shell::recycle::Apartment::admit(refused).is_none());
        assert_eq!(left(), before);
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod unix {
    use crate::native_ui::shell;

    #[test]
    fn revealing_without_any_helper_installed_reports_failure() {
        let dir = tempfile::tempdir().expect("dir");
        let item = dir.path().join("shown.txt");
        std::fs::write(&item, "x").expect("item");
        assert!(!shell::os::reveal_with(&item, |_| false));
        assert!(!shell::os::reveal_with(&dir.path().join("gone"), |_| false));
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
        let moved = shell::os::trash_with(&item, Some(trash), "d", |_, _| {
            panic!("gio must not run against a Trash Ardia refused")
        });
        assert_eq!(moved, shell::Trashed::NotMoved);
        assert_eq!(std::fs::read_to_string(&item).expect("kept"), "mine");
        let elsewhere = shell::os::trash_with(&item, None, "d", |_, _| shell::Trashed::NotMoved);
        assert_eq!(elsewhere, shell::Trashed::NotMoved);
    }

    #[test]
    fn a_gio_trash_ardia_cant_find_again_is_moved_to_an_unknown_place() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;
        assert_eq!(
            shell::os::gio_landing(None),
            shell::Trashed::Moved { landed: None }
        );
        let raw = std::path::PathBuf::from(OsString::from_vec(b"/t/files/\xff".to_vec()));
        assert_eq!(
            shell::os::gio_landing(Some(raw.clone())),
            shell::Trashed::Moved { landed: Some(raw) }
        );
        assert_eq!(
            shell::os::gio_landing(Some(std::path::PathBuf::from("/t/files/a"))),
            shell::Trashed::Moved {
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
        let moved = shell::os::trash_with(&item, Some(locked.join("Trash")), "d", |_, _| {
            called_gio = true;
            shell::Trashed::NotMoved
        });
        assert_eq!(moved, shell::Trashed::NotMoved);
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
            shell::os::tool_in(helper, Some(&path_env), &root),
            Some(private_bin.join(helper))
        );
        let safe_env = shell::os::safe_path_env_under(Some(&path_env), &root);
        let kept: Vec<_> = std::env::split_paths(&safe_env).collect();
        assert!(!kept.contains(&nested_under_shared));
        assert!(kept.contains(&private_bin));
        let shared_only = std::env::join_paths([&nested_under_shared]).expect("shared only");
        assert_eq!(
            shell::os::tool_in(helper, Some(&shared_only), std::path::Path::new("/")),
            None
        );
    }
}
