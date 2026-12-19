use super::*;
use crate::sync_engine::vault::PlainFolders;

#[test]
fn the_directory_reads_writes_and_refuses_like_the_swift_one() {
    let parent = tempfile::tempdir().unwrap();
    let made = create(&parent.path().to_string_lossy(), None, "Team: Links").unwrap();
    assert!(made.path.ends_with("Team- Links"));
    let again = create(&parent.path().to_string_lossy(), None, "Team: Links").unwrap();
    assert!(again.path.ends_with("Team- Links 2"));
    assert!(discard(&again));
    let ops = vec![
        FolderOp::Write {
            path: "Docs.webloc".into(),
            text: sf::webloc_text("https://docs.example/", Some("id1")),
            create: true,
            expect: None,
        },
        FolderOp::Mkdir {
            path: "Reading".into(),
        },
        FolderOp::Write {
            path: "Reading/Essay.webloc".into(),
            text: sf::webloc_text("https://essay.example/", None),
            create: true,
            expect: None,
        },
        FolderOp::Write {
            path: sf::MANIFEST.into(),
            text: sf::manifest_text(&["Docs.webloc".into(), "Reading".into()]),
            create: false,
            expect: None,
        },
    ];
    assert!(
        apply(&made.path, Some(made.identity), &ops, &PlainFolders)
            .unwrap()
            .is_empty()
    );
    std::fs::write(Path::new(&made.path).join(".Later.webloc.icloud"), b"").unwrap();
    std::fs::write(Path::new(&made.path).join("notes.txt"), b"x").unwrap();
    let Listing::Found(level) = read(&made.path, Some(made.identity), &PlainFolders) else {
        panic!("listing")
    };
    assert_eq!(
        level.manifest,
        Some(vec!["Docs.webloc".to_owned(), "Reading".to_owned()])
    );
    assert!(level.entries.iter().any(|e| matches!(e, RemoteEntry::Link { file, url, id } if file == "Docs.webloc" && url == "https://docs.example/" && id.as_deref() == Some("id1"))));
    assert!(
        level.entries.iter().any(
            |e| matches!(e, RemoteEntry::Held { file, waiting: true } if file == "Later.webloc")
        )
    );
    assert!(
        level.entries.iter().any(
            |e| matches!(e, RemoteEntry::Held { file, waiting: false } if file == "notes.txt")
        )
    );
    assert!(
        level
            .entries
            .iter()
            .any(|e| matches!(e, RemoteEntry::Dir { file, .. } if file == "Reading"))
    );
    let conflict = apply(
        &made.path,
        Some(made.identity),
        &[FolderOp::Write {
            path: "Docs.webloc".into(),
            text: sf::webloc_text("https://x/", None),
            create: true,
            expect: None,
        }],
        &PlainFolders,
    )
    .unwrap();
    assert_eq!(conflict, vec!["Docs.webloc".to_owned()]);
    let kept = apply(
        &made.path,
        Some(made.identity),
        &[FolderOp::Delete {
            path: "Docs.webloc".into(),
            expect: "https://other/".into(),
        }],
        &PlainFolders,
    )
    .unwrap();
    assert!(kept.is_empty() && Path::new(&made.path).join("Docs.webloc").exists());
    assert!(
        apply(
            &made.path,
            Some(made.identity),
            &[FolderOp::Write {
                path: "../escape.webloc".into(),
                text: String::new(),
                create: true,
                expect: None
            }],
            &PlainFolders
        )
        .is_err()
    );
    assert!(matches!(resolve("/"), Err(FolderError::Refused(_))));
    assert!(matches!(
        read(
            &made.path,
            Some(Identity {
                device: 1,
                inode: 2
            }),
            &PlainFolders
        ),
        Listing::Failed(_)
    ));
    let mut folders = HashMap::new();
    folders.insert(
        ("default".to_owned(), "g1".to_owned()),
        Folder {
            path: made.path.clone(),
            base: Vec::new(),
            added_at: 5,
            identity: Some(made.identity),
        },
    );
    save_folders(parent.path(), &folders, None).unwrap();
    assert_eq!(load_folders(parent.path()), folders);
    assert_eq!(file_url_of("/a b/c").as_deref(), Some("file:///a%20b/c/"));
    assert_eq!(
        status_text(&SharedFolderState::Waiting(2), "/x"),
        "Waiting for 2 links to download"
    );
}

#[test]
fn a_symlink_is_held_when_scanned_and_refused_as_a_write_target() {
    let parent = tempfile::tempdir().unwrap();
    let made = create(&parent.path().to_string_lossy(), None, "Links").unwrap();
    let name = "Alias.webloc";
    let target = parent.path().join("Original.webloc");
    std::fs::write(&target, b"original").unwrap();
    std::os::unix::fs::symlink(&target, Path::new(&made.path).join(name)).unwrap();
    let Listing::Found(level) = read(&made.path, Some(made.identity), &PlainFolders) else {
        panic!("listing")
    };
    assert!(
        level.entries.iter().any(
            |entry| matches!(entry, RemoteEntry::Held { file, waiting: false } if file == name)
        )
    );
    let op = FolderOp::Write {
        path: name.into(),
        text: sf::webloc_text("https://docs.example/", None),
        create: false,
        expect: None,
    };
    assert_eq!(
        apply(&made.path, Some(made.identity), &[op], &PlainFolders),
        Err(OUTSIDE.to_owned())
    );
    assert_eq!(std::fs::read(target).unwrap(), b"original");
}

#[test]
fn folder_urls_are_well_formed_for_posix_drive_and_unc_paths() {
    for (path, url) in [
        ("/Users/me/My Projects", "file:///Users/me/My%20Projects/"),
        ("/", "file:///"),
        ("/tmp/a#b?c%20d", "file:///tmp/a%23b%3Fc%2520d/"),
        (r"C:\Users\me\Projects", "file:///C:/Users/me/Projects/"),
        (r"C:\", "file:///C:/"),
        (r"C:\Users\me\Projects\", "file:///C:/Users/me/Projects/"),
        (r"\\?\C:\Users\me\Projects", "file:///C:/Users/me/Projects/"),
        (r"\\server\share\dir", "file://server/share/dir/"),
        (r"\\?\UNC\server\share\dir", "file://server/share/dir/"),
    ] {
        assert_eq!(file_url_of(path).as_deref(), Some(url), "{path:?}");
    }
    assert_eq!(file_url_of("relative/dir"), None);
}
