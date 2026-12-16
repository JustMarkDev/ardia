use ardia_state::actions::{Action, NewTab};
use ardia_state::model::{Orientation, TabPin};
use ardia_state::persistence::DataDir;
use ardia_state::persistence::documents::{PINS_BACKUP, load_pin_backups};
use ardia_state::persistence::session::{LoadOptions, SESSION};
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserStore, ProfileId, TabId, WindowId};
use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;

fn open_store(dir: &DataDir) -> BrowserStore {
    let (store, _) = BrowserStore::open(dir.clone(), LoadOptions::default()).expect("open store");
    store
}

fn open_window_with_pins(store: &BrowserStore) -> (WindowId, ProfileId, TabId, TabId) {
    let win = store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: Some("https://mail.example/".into()),
            frame: None,
        })
        .unwrap()
        .window
        .unwrap();
    let profile = store.snapshot().windows[&win].profile_id.clone();
    let tile = store.snapshot().windows[&win].tab_ids[0].clone();
    store
        .dispatch(Action::SetPin {
            tab: tile.clone(),
            pin: Some(TabPin::TILE),
        })
        .unwrap();
    let row = store
        .dispatch(Action::NewTab {
            window: win.clone(),
            tab: NewTab {
                url: Some("https://docs.example/".into()),
                profile: Some(profile.clone()),
                background: true,
                pin: Some(TabPin::Row),
                ..Default::default()
            },
        })
        .unwrap()
        .tab
        .unwrap();
    assert!(store.flush(Duration::from_secs(5)));
    (win, profile, tile, row)
}

#[test]
fn dropping_pins_writes_pins_backup_json_before_session_json() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::new(tmp.path());
    let store = open_store(&dir);
    let (_win, profile, tile, _row) = open_window_with_pins(&store);
    assert!(
        load_pin_backups(&dir).is_empty(),
        "saving new pins creates no backup"
    );

    store
        .dispatch(Action::SetPin {
            tab: tile,
            pin: None,
        })
        .unwrap();
    assert!(store.flush(Duration::from_secs(5)));

    let backups = load_pin_backups(&dir);
    assert_eq!(backups.len(), 1, "dropping a pin writes one backup entry");
    assert_eq!(backups[0].dropped.get(profile.as_str()), Some(&1));
    let saved = backups[0]
        .pins
        .get(profile.as_str())
        .expect("profile pins backed up");
    let urls: Vec<&str> = saved.tabs.iter().map(|t| t.snapshot.url.as_str()).collect();
    assert!(urls.contains(&"https://mail.example/"), "{urls:?}");
    assert!(urls.contains(&"https://docs.example/"), "{urls:?}");
    assert!(
        saved.tabs.iter().all(|t| t.restore_from.is_none()),
        "backed-up pins strip transient restoreFrom handles"
    );
}

#[test]
fn closing_window_to_park_or_deleting_profile_writes_no_pin_backup() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::new(tmp.path());
    let store = open_store(&dir);
    let (win, _profile, _tile, _row) = open_window_with_pins(&store);
    store.dispatch(Action::CloseWindow { window: win }).unwrap();
    assert!(store.flush(Duration::from_secs(5)));
    assert!(
        load_pin_backups(&dir).is_empty(),
        "closing the last window parks its pins instead of dropping them"
    );

    let work = store
        .dispatch(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .unwrap()
        .profile
        .unwrap();
    let work_win = store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: Some(work.clone()),
            url: Some("https://work.example/".into()),
            frame: None,
        })
        .unwrap()
        .window
        .unwrap();
    let work_tab = store.snapshot().windows[&work_win].tab_ids[0].clone();
    store
        .dispatch(Action::SetPin {
            tab: work_tab,
            pin: Some(TabPin::TILE),
        })
        .unwrap();
    assert!(store.flush(Duration::from_secs(5)));
    store
        .dispatch(Action::DeleteProfile { profile: work })
        .unwrap();
    assert!(store.flush(Duration::from_secs(5)));
    assert!(
        load_pin_backups(&dir).is_empty(),
        "deleting a profile intentionally discards its pins without creating a backup"
    );
}

#[test]
fn backup_preserves_pinned_folders_splits_and_duplicate_url_pins() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::new(tmp.path());
    let store = open_store(&dir);
    let win = store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: Some("https://same.example/".into()),
            frame: None,
        })
        .unwrap()
        .window
        .unwrap();
    let profile = store.snapshot().windows[&win].profile_id.clone();
    let dup_a = store.snapshot().windows[&win].tab_ids[0].clone();
    let dup_b = store
        .dispatch(Action::NewTab {
            window: win.clone(),
            tab: NewTab {
                url: Some("https://same.example/".into()),
                profile: Some(profile.clone()),
                background: true,
                ..Default::default()
            },
        })
        .unwrap()
        .tab
        .unwrap();
    for tab in [&dup_a, &dup_b] {
        store
            .dispatch(Action::SetPin {
                tab: tab.clone(),
                pin: Some(TabPin::Row),
            })
            .unwrap();
    }
    store
        .dispatch(Action::SplitTabs {
            tabs: vec![dup_a.clone(), dup_b],
            orientation: Orientation::Vertical,
        })
        .unwrap();
    let f1 = store
        .dispatch(Action::NewTab {
            window: win,
            tab: NewTab {
                url: Some("https://folder.example/".into()),
                profile: Some(profile.clone()),
                background: true,
                ..Default::default()
            },
        })
        .unwrap()
        .tab
        .unwrap();
    store
        .dispatch(Action::GroupTabs {
            tabs: vec![f1],
            name: "Pinned Folder".into(),
            pinned: true,
        })
        .unwrap();
    assert!(store.flush(Duration::from_secs(5)));

    store
        .dispatch(Action::SetPin {
            tab: dup_a,
            pin: None,
        })
        .unwrap();
    assert!(store.flush(Duration::from_secs(5)));

    let backups = load_pin_backups(&dir);
    assert_eq!(backups.len(), 1);
    let park = backups[0].pins.get(profile.as_str()).unwrap();
    let same_count = park
        .tabs
        .iter()
        .filter(|t| t.snapshot.url == "https://same.example/")
        .count();
    assert_eq!(same_count, 2, "both same-URL pins are preserved in backup");
    assert_eq!(park.groups.len(), 1);
    assert_eq!(park.groups[0].name, "Pinned Folder");
    assert_eq!(park.splits.as_ref().map(Vec::len), Some(1));
}

#[test]
fn corrupt_pins_backup_is_left_untouched_and_new_backups_go_beside_it() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::new(tmp.path());
    dir.write_atomic(PINS_BACKUP, b"{ not json").unwrap();
    let store = open_store(&dir);
    let (_win, _profile, tile, row) = open_window_with_pins(&store);

    store
        .dispatch(Action::SetPin {
            tab: tile,
            pin: None,
        })
        .unwrap();
    assert!(store.flush(Duration::from_secs(5)));
    store
        .dispatch(Action::SetPin {
            tab: row,
            pin: None,
        })
        .unwrap();
    assert!(store.flush(Duration::from_secs(5)));

    assert_eq!(
        std::fs::read(tmp.path().join(PINS_BACKUP)).unwrap(),
        b"{ not json",
        "an unreadable pins-backup.json must never be overwritten or renamed"
    );
    let beside: Vec<String> = dir
        .list("pins-backup-")
        .into_iter()
        .filter(|n| n.ends_with(".json"))
        .collect();
    assert_eq!(
        beside.len(),
        2,
        "two dropped-pin saves produce two distinct beside backup files: {beside:?}"
    );
    for name in &beside {
        let doc = dir
            .read_json(name, ardia_state::persistence::Limits::DOCUMENT)
            .unwrap()
            .unwrap();
        assert_eq!(doc["version"], 1);
        assert_eq!(doc["backups"].as_array().map(Vec::len), Some(1));
    }
}

#[cfg(unix)]
#[test]
fn failed_backup_write_holds_session_json_and_quitting_keeps_old_session() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::new(tmp.path());
    let store = open_store(&dir);
    let (_win, _profile, tile, _row) = open_window_with_pins(&store);
    let before_session = std::fs::read(tmp.path().join(SESSION)).unwrap();

    std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
    store
        .dispatch(Action::SetPin {
            tab: tile,
            pin: None,
        })
        .unwrap();
    let settled = store.save_and_close_by(Instant::now() + Duration::from_secs(5));
    std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(0o755)).unwrap();

    assert!(settled.finished, "quit finishes promptly without hanging");
    assert!(
        !settled.succeeded,
        "save reports failure when backup cannot be written"
    );
    assert!(
        store
            .last_save_error()
            .is_some_and(|e| e.contains("pin backup")),
        "save failed specifically at pin backup before touching session.json: {:?}",
        store.last_save_error()
    );
    assert!(
        store.pin_backup_stats().failures >= 1,
        "backup failure is recorded in pin_backup_stats"
    );
    assert_eq!(
        std::fs::read(tmp.path().join(SESSION)).unwrap(),
        before_session,
        "old session.json with all pins intact is kept when backup fails"
    );
}

#[test]
fn upgrade_from_0249_profile_keeps_all_pins_and_guards_subsequent_drops() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::new(tmp.path());
    let doc = serde_json::json!({
        "version": 11,
        "profiles": {
            "default": {"id": "default", "name": "Personal", "color": "plum", "icon": null, "createdAt": 0},
            "work": {"id": "work", "name": "Work", "color": "blue", "icon": null, "createdAt": 1}
        },
        "profileOrder": ["default", "work"],
        "settings": {},
        "settingsMeta": {"chosen": [], "inferred": []},
        "windows": [{
            "id": "w1",
            "kind": "main",
            "profileId": "default",
            "tabIds": ["t1", "t2", "t3"],
            "activeTabIds": {"default": "t1", "work": "t3"},
            "frame": [0, 0, 1200, 800],
            "createdAt": 1
        }],
        "windowOrder": ["w1"],
        "focusedWindowId": "w1",
        "lastProfileId": "default",
        "tabs": [
            {"id": "t1", "windowId": "w1", "profileId": "default", "url": "https://home.example/", "title": "Home", "pin": {"as": "tile"}, "pinnedUrl": "https://home.example/", "page": {"kind": "idle"}, "createdAt": 1, "lastActiveAt": 2},
            {"id": "t2", "windowId": "w1", "profileId": "default", "url": "https://open.example/", "title": "Open", "page": {"kind": "idle"}, "createdAt": 1, "lastActiveAt": 2},
            {"id": "t3", "windowId": "w1", "profileId": "work", "url": "https://loose.work/", "title": "Loose Work", "page": {"kind": "idle"}, "createdAt": 1, "lastActiveAt": 2}
        ],
        "groups": [],
        "splits": [],
        "closedTabs": [],
        "closedWindows": [],
        "closedGroups": [],
        "deletedGroups": [],
        "cleanedTabs": [],
        "parkedPins": {
            "work": {
                "tabs": [
                    {"id": "wt1", "url": "https://mail.work/", "pinnedUrl": "https://mail.work/", "profileId": "work", "pin": {"as": "tile"}, "groupId": null},
                    {"id": "wr1", "url": "https://docs.work/", "pinnedUrl": "https://docs.work/", "profileId": "work", "pin": {"as": "row"}, "groupId": null},
                    {"id": "wg1", "url": "https://spec.work/", "pinnedUrl": "https://spec.work/", "profileId": "work", "pin": null, "groupId": "grp-work"}
                ],
                "groups": [
                    {"id": "grp-work", "name": "Work Folder", "icon": null, "color": "blue", "collapsed": false, "parentId": null}
                ]
            }
        },
        "pinChoices": {},
        "pinSync": {},
        "topAppsMerged": "",
        "orphanedProfileData": []
    });
    dir.write_atomic(SESSION, doc.to_string().as_bytes())
        .unwrap();

    let store = open_store(&dir);
    let work = ProfileId::new("work");
    store
        .dispatch(Action::SwitchProfile {
            window: WindowId::new("w1"),
            profile: work.clone(),
        })
        .unwrap();
    assert!(store.flush(Duration::from_secs(5)));
    assert!(
        load_pin_backups(&dir).is_empty(),
        "adopting parked pins on switch drops nothing and writes no backup"
    );

    let snap = store.snapshot();
    assert!(!snap.persisted.parked_pins.contains_key(&work));
    let work_tile = snap
        .tabs
        .values()
        .find(|t| t.profile_id == work && t.pin == Some(TabPin::TILE))
        .expect("work tile adopted")
        .id
        .clone();
    drop(store);

    let reloaded = open_store(&dir);
    assert!(
        reloaded
            .snapshot()
            .tabs
            .values()
            .any(|t| t.profile_id == work
                && t.url == "https://mail.work/"
                && t.pin == Some(TabPin::TILE))
    );
    assert!(
        reloaded
            .snapshot()
            .groups
            .values()
            .any(|g| g.profile_id == work && g.pinned && g.name == "Work Folder")
    );

    reloaded
        .dispatch(Action::SetPin {
            tab: work_tile,
            pin: None,
        })
        .unwrap();
    assert!(reloaded.flush(Duration::from_secs(5)));
    let backups = load_pin_backups(&dir);
    assert_eq!(backups.len(), 1);
    assert_eq!(backups[0].dropped.get("work"), Some(&1));
    let saved_work = backups[0].pins.get("work").expect("work pins backed up");
    assert_eq!(saved_work.tabs.len(), 3);
    assert_eq!(saved_work.groups.len(), 1);
}
