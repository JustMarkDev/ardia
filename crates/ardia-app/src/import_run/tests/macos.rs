use crate::import_readers::fixture;
use crate::import_run::tests::{apply, coordinator};
use crate::import_run::*;
use ardia_ui::host_data::{ImportBrowserProfile, ImportPlan};
use std::sync::atomic::{AtomicBool, Ordering};

#[test]
fn the_safari_export_brings_bookmarks_history_and_passwords() {
    let plan = ImportPlan {
        source_id: SAFARI_EXPORT.into(),
        source_name: "Safari".into(),
        profiles: Vec::new(),
        kinds: vec!["bookmarks".into(), "history".into(), "passwords".into()],
        target: None,
        file: Some(fixture("safari/Safari Export.zip").display().to_string()),
        ..Default::default()
    };
    let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
    assert!(read[0].bookmarks.as_ref().is_some_and(Result::is_ok));
    assert!(
        read[0]
            .history
            .as_ref()
            .is_some_and(|h| h.as_ref().is_ok_and(|h| !h.is_empty()))
    );
    assert!(
        read[0]
            .passwords
            .as_ref()
            .is_some_and(|p| p.as_ref().is_ok_and(|p| !p.is_empty()))
    );
}

#[test]
fn safari_direct_reads_the_library_folder() {
    let plan = ImportPlan {
        source_id: SAFARI.into(),
        source_name: "Safari".into(),
        kinds: vec!["bookmarks".into(), "history".into()],
        ..ImportPlan::default()
    };
    let read = read_plan(&plan, Some(&fixture("home")), &AtomicBool::new(false)).unwrap();
    assert!(read[0].bookmarks.as_ref().is_some_and(Result::is_ok));
    assert!(read[0].history.as_ref().is_some_and(Result::is_ok));
    let missing = read_plan(&plan, Some(&fixture("nowhere")), &AtomicBool::new(false));
    assert_eq!(
        missing.err().as_deref(),
        Some(crate::import_readers::safari::FULL_DISK_ACCESS_NEEDED)
    );
}

#[test]
fn firefox_and_zen_profiles_read_like_the_old_importer() {
    let root = fixture("home/Library/Application Support/Firefox");
    let firefox = crate::import::definition("firefox").unwrap();
    let profiles = crate::import::firefox_profiles(firefox, &root);
    let default = profiles.iter().find(|p| p.is_default).unwrap().clone();
    let plan = ImportPlan {
        source_id: "firefox".into(),
        source_name: "Firefox".into(),
        profiles: vec![default],
        kinds: ["bookmarks", "history", "tabs", "passwords", "cookies"]
            .iter()
            .map(|k| (*k).to_owned())
            .collect(),
        ..Default::default()
    };
    assert!(needs_unlock(&plan));
    let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
    assert_eq!(
        read[0]
            .bookmarks
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .link_count(),
        4
    );
    assert_eq!(read[0].history.as_ref().unwrap().as_ref().unwrap().len(), 4);
    assert_eq!(read[0].tabs.as_ref().unwrap().as_ref().unwrap().len(), 3);
    assert_eq!(
        read[0].passwords.as_ref().unwrap().as_ref().unwrap().len(),
        2
    );
    assert_eq!(read[0].cookies.as_ref().unwrap().as_ref().unwrap().len(), 6);

    let zen_root = fixture("home/Library/Application Support/zen");
    let zen = crate::import::definition("zen").unwrap();
    let zen_profiles = crate::import::firefox_profiles(zen, &zen_root);
    let main = zen_profiles.iter().find(|p| p.is_default).unwrap().clone();
    assert_eq!(main.spaces.len(), 2);
    let plan = ImportPlan {
        source_id: "zen".into(),
        source_name: "Zen".into(),
        profiles: vec![main],
        kinds: vec![
            "tabs".into(),
            "spaces".into(),
            "pinnedTabs".into(),
            "favorites".into(),
        ],
        ..Default::default()
    };
    let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
    assert_eq!(read[0].spaces.as_ref().unwrap().as_ref().unwrap().len(), 2);
    assert!(read[0].favorites.is_some());
}

fn dia_plan(kinds: &[&str], without_key: bool) -> ImportPlan {
    ImportPlan {
        source_id: "dia".into(),
        source_name: "Dia".into(),
        profiles: vec![ImportBrowserProfile {
            id: "Default".into(),
            name: "Personal".into(),
            path: fixture("home/Library/Application Support/Dia/User Data/Default")
                .display()
                .to_string(),
            is_default: true,
            dia_sidebar: true,
            tabs_need_key: true,
            ..Default::default()
        }],
        kinds: kinds.iter().map(|k| (*k).to_owned()).collect(),
        without_key,
        ..Default::default()
    }
}

#[test]
fn dia_reads_its_sidebar_file_with_the_key_and_asks_dia_without_it() {
    use std::sync::atomic::AtomicUsize;
    let asked = AtomicUsize::new(0);
    let reader = || {
        asked.fetch_add(1, Ordering::SeqCst);
        Some(Ok(crate::import_readers::dia_tabs::DiaTabsResult::default()))
    };
    let key = crate::import_readers::chromium_secrets::derive_key(b"ardia-fixture-secret");
    let plan = dia_plan(&["tabs", "pinnedTabs", "favorites"], false);
    let read = read_plan_reading(
        &plan,
        None,
        &AtomicBool::new(false),
        Some(key),
        true,
        &reader,
    )
    .unwrap();
    let (spaces, primary) = read[0]
        .dia_spaces
        .clone()
        .expect("the sidebar file was read");
    assert!(!spaces.is_empty());
    assert_eq!(primary.as_deref(), Some("space-home"));
    assert!(read[0].dia.file && !read[0].dia.apple_script);
    assert_eq!(
        asked.load(Ordering::SeqCst),
        0,
        "Dia isn't asked when its file reads"
    );

    let skipped = dia_plan(&["tabs", "pinnedTabs", "favorites"], true);
    let read =
        read_plan_reading(&skipped, None, &AtomicBool::new(false), None, true, &reader).unwrap();
    assert!(read[0].dia_spaces.is_none());
    assert!(read[0].dia.apple_script);
    assert!(read[0].refused.contains(&"favorites"));
    assert!(read[0].notes.iter().any(|n| n == FAVORITES_LOCKED));
    assert_eq!(asked.load(Ordering::SeqCst), 1);

    let wrong = crate::import_readers::chromium_secrets::derive_key(b"nope");
    let read = read_plan_reading(
        &plan,
        None,
        &AtomicBool::new(false),
        Some(wrong),
        true,
        &reader,
    )
    .unwrap();
    assert!(read[0].dia.unreadable && read[0].dia.apple_script);
    assert!(read[0].notes.iter().any(|n| n == SIDEBAR_UNREAD));
}

#[test]
fn dia_sidebar_spaces_become_profiles_with_nested_groups() {
    let key = crate::import_readers::chromium_secrets::derive_key(b"ardia-fixture-secret");
    let plan = dia_plan(&["tabs", "pinnedTabs", "favorites"], false);
    let read = read_plan_reading(
        &plan,
        None,
        &AtomicBool::new(false),
        Some(key),
        true,
        &|| None,
    )
    .unwrap();
    let app = coordinator(|_| {});
    apply(&app, plan, read);
    let state = app.store().snapshot();
    let research = state
        .groups
        .values()
        .find(|g| g.name == "Research")
        .expect("Dia's open group");
    let sources = state
        .groups
        .values()
        .find(|g| g.name == "Sources")
        .expect("its nested folder");
    assert_eq!(sources.parent_id.as_ref(), Some(&research.id));
    assert!(!research.pinned);
}

#[test]
fn zen_container_spaces_get_their_own_data_profile() {
    let root = fixture("home/Library/Application Support/zen");
    let zen = crate::import::definition("zen").unwrap();
    let boxes = crate::import::firefox_profiles(zen, &root)
        .into_iter()
        .find(|p| p.id.contains("Containers"))
        .unwrap();
    let plan = ImportPlan {
        source_id: "zen".into(),
        source_name: "Zen".into(),
        profiles: vec![boxes],
        kinds: vec![
            "tabs".into(),
            "spaces".into(),
            "pinnedTabs".into(),
            "favorites".into(),
        ],
        ..Default::default()
    };
    let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
    let app = coordinator(|_| {});
    apply(&app, plan, read);
    let state = app.store().snapshot();
    assert_eq!(state.profile_order.len(), 4);
    let sharing = state
        .profile_order
        .iter()
        .filter_map(|id| state.profile(id.as_str()))
        .filter(|p| p.data_id.is_some())
        .count();
    assert_eq!(
        sharing, 1,
        "only Side shares Home's data; the container spaces keep their own"
    );
}

#[test]
fn safari_without_a_bookmarks_file_skips_bookmarks_and_a_corrupt_one_fails() {
    let home = tempfile::tempdir().unwrap();
    let safari = home.path().join("Library/Safari");
    std::fs::create_dir_all(&safari).unwrap();
    std::fs::copy(
        fixture("home/Library/Safari/History.db"),
        safari.join("History.db"),
    )
    .unwrap();
    let plan = ImportPlan {
        source_id: SAFARI.into(),
        source_name: "Safari".into(),
        kinds: vec!["bookmarks".into(), "history".into()],
        ..ImportPlan::default()
    };
    let read = read_plan(&plan, Some(home.path()), &AtomicBool::new(false)).unwrap();
    assert!(read[0].bookmarks.is_none());
    assert!(read[0].history.as_ref().is_some_and(Result::is_ok));
    std::fs::write(safari.join("Bookmarks.plist"), b"not a plist").unwrap();
    let read = read_plan(&plan, Some(home.path()), &AtomicBool::new(false)).unwrap();
    assert!(read[0].bookmarks.as_ref().is_some_and(Result::is_err));
}
