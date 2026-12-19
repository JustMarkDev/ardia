use crate::arc_extras::{ICON_CACHE_FOLDER, cached_favicons, icon_file_name};
use crate::chromium_sessions::{load, needs_key, parse};
use crate::{fixture, support};
use std::collections::HashMap;

#[test]
fn icon_files_are_named_by_the_md5_of_the_item_id_and_must_sit_inside_arc() {
    assert_eq!(icon_file_name("T-1"), "b0c453d8de3950e1c5097f75ea6c5502");
    assert_eq!(icon_file_name(""), "d41d8cd98f00b204e9800998ecf8427e");
    let arc = support("Arc");
    let items: HashMap<String, String> =
        [("https://calendar.example/".to_owned(), "T-1".to_owned())]
            .into_iter()
            .collect();
    let pages = vec!["https://calendar.example/".to_owned()];
    assert_eq!(
        cached_favicons(&arc.join(ICON_CACHE_FOLDER), &arc, &items, &pages, &[]).len(),
        1
    );
    let outside = tempfile::tempdir().unwrap();
    assert!(
        cached_favicons(
            &arc.join(ICON_CACHE_FOLDER),
            outside.path(),
            &items,
            &pages,
            &[]
        )
        .is_empty()
    );
}

#[test]
fn encrypted_sessions_decrypt_with_the_safe_storage_key() {
    let key = crate::chromium_secrets::derive_key(b"ardia-fixture-secret");
    let data = std::fs::read(fixture("misc/Session_v5_encrypted")).unwrap();
    assert_eq!(parse(&data, Some(&key)).unwrap().tabs.len(), 5);
    assert!(parse(&data, None).is_err());
    let profile = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(profile.path().join("Sessions")).unwrap();
    std::fs::create_dir_all(profile.path().join("Sessions_Encrypted")).unwrap();
    std::fs::write(
        profile.path().join("Sessions/Session_13432694400000000"),
        [0x53, 0x4E, 0x53, 0x53, 3, 0, 0, 0],
    )
    .unwrap();
    std::fs::copy(
        support("BraveSoftware/Brave-Browser-Beta/Profile 1/Sessions_Encrypted/Session_13432694400000000"),
        profile
            .path()
            .join("Sessions_Encrypted/Session_13432694401000000"),
    )
    .unwrap();
    assert!(needs_key(profile.path()));
    assert!(load(profile.path(), None).is_err());
    assert_eq!(load(profile.path(), Some(&key)).unwrap().tabs.len(), 2);
}
