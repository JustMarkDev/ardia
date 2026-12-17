use super::read::firefox::zen_session_failure;
use super::read::{arc_folder_of_plan, if_present};
use super::*;
use crate::import_readers::fixture;

fn chrome_plan(kinds: &[&str]) -> ImportPlan {
    ImportPlan {
        source_id: "chrome".into(),
        source_name: "Chrome".into(),
        profiles: vec![ImportBrowserProfile {
            id: "Default".into(),
            name: "Person".into(),
            path: fixture("home/Library/Application Support/Google/Chrome/Default")
                .display()
                .to_string(),
            email: None,
            is_default: true,
            ..Default::default()
        }],
        kinds: kinds.iter().map(|k| (*k).to_owned()).collect(),
        target: None,
        file: None,
        ..Default::default()
    }
}

#[test]
fn a_chromium_profile_reads_bookmarks_history_and_extensions_without_unlocking() {
    let plan = chrome_plan(&["bookmarks", "history", "extensions"]);
    assert!(!needs_unlock(&plan));
    let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
    assert_eq!(read.len(), 1);
    assert!(read[0].bookmarks.as_ref().is_some_and(Result::is_ok));
    #[cfg(target_os = "macos")]
    assert!(
        read[0]
            .history
            .as_ref()
            .is_some_and(|h| h.as_ref().is_ok_and(|h| !h.is_empty()))
    );
    assert!(read[0].extensions.is_some());
    assert!(read[0].passwords.is_none() && read[0].cookies.is_none());
}

#[test]
fn a_profile_is_read_for_the_files_it_has_now() {
    let empty = tempfile::tempdir().unwrap();
    let mut plan = chrome_plan(&["bookmarks", "history"]);
    plan.profiles[0].kinds = vec!["bookmarks".into()];
    plan.profiles.push(ImportBrowserProfile {
        id: "Profile 1".into(),
        name: "Other".into(),
        path: empty.path().display().to_string(),
        kinds: vec!["extensions".into()],
        ..Default::default()
    });
    let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
    assert_eq!(read.len(), 2);
    assert!(read[1].bookmarks.is_none() && read[1].history.is_none());
    assert!(read[0].bookmarks.as_ref().is_some_and(Result::is_ok));
    assert!(read[0].history.is_some());
}

#[test]
fn encrypted_kinds_ask_to_unlock() {
    assert!(needs_unlock(&chrome_plan(&["bookmarks", "passwords"])));
    assert!(needs_unlock(&chrome_plan(&["cookies"])));
    assert!(!needs_unlock(&chrome_plan(&["history"])));
}

#[cfg(target_os = "macos")]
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

#[cfg(target_os = "macos")]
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

fn coordinator(setup: impl FnOnce(&ardia_engine::MockBrowserEngine)) -> Arc<AppCoordinator> {
    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("import"),
    ));
    let engine = ardia_engine::MockBrowserEngine::started();
    setup(&engine);
    let engine: Arc<dyn ardia_engine::BrowserEngine> = Arc::new(engine);
    let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    app.start();
    app.pump();
    app
}

fn apply(app: &AppCoordinator, plan: ImportPlan, read: Vec<ReadProfile>) -> u64 {
    let _serial = crate::telemetry::test_client::serial();
    apply_under(app, plan, read, ardia_telemetry::consent_now())
}

fn apply_under(
    app: &AppCoordinator,
    plan: ImportPlan,
    read: Vec<ReadProfile>,
    consent: Option<ardia_telemetry::Consent>,
) -> u64 {
    let run = app.begin_import(
        &plan.source_name,
        stages_for(&ImportRequest {
            source: plan.source_id.clone(),
            data: plan.kinds.clone(),
        }),
    );
    app.update_import(run, |progress| start_stages(&mut progress.stages));
    let cancel = Arc::new(AtomicBool::new(false));
    app.apply_import(run, &cancel, plan, Ok(read), consent);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !app.import_progress().is_some_and(|p| p.finished) {
        assert!(std::time::Instant::now() < deadline, "the import finishes");
        app.pump();
        app.poll_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    run
}

fn history_read(rows: usize) -> Vec<ReadProfile> {
    vec![ReadProfile {
        history: Some(Ok((0..rows)
            .map(|n| HistoryEntry {
                url: format!("https://h{n}.example/"),
                title: String::new(),
                visits: 1,
                last_visit_ms: 1.0,
            })
            .collect())),
        ..ReadProfile::default()
    }]
}

#[test]
fn history_counts_only_what_the_engine_accepted() {
    let app = coordinator(|engine| {
        engine.set_service_handler("ac_history_import", |_, _| {
            Err(ardia_engine::EngineError::Failed("disk full".into()))
        });
    });
    apply(&app, chrome_plan(&["history"]), history_read(3));
    let stage = app
        .import_progress()
        .unwrap()
        .stage("history")
        .cloned()
        .unwrap();
    assert_eq!(stage.done, 0);
    assert!(matches!(stage.state, StageState::Failed(_)));

    let app = coordinator(|engine| {
        engine.set_service_handler("ac_history_import", |_, _| Ok(json!({ "ok": true })));
    });
    apply(&app, chrome_plan(&["history"]), history_read(3));
    let stage = app
        .import_progress()
        .unwrap()
        .stage("history")
        .cloned()
        .unwrap();
    assert_eq!((stage.done, stage.state), (3, StageState::Done));
}

fn arc_plan(spaces: &[&str]) -> ImportPlan {
    ImportPlan {
        source_id: "arc".into(),
        source_name: "Arc".into(),
        profiles: vec![ImportBrowserProfile {
            id: "Default".into(),
            name: "Default".into(),
            path: fixture("home/Library/Application Support/Arc/User Data/Default")
                .display()
                .to_string(),
            is_default: true,
            ..Default::default()
        }],
        kinds: vec!["tabs".into(), "spaces".into(), "pinnedTabs".into()],
        spaces: spaces.iter().map(|s| (*s).to_owned()).collect(),
        ..Default::default()
    }
}

#[test]
fn arc_spaces_become_profiles_with_their_pinned_and_open_tabs() {
    let home = fixture("home");
    let sidebar =
        crate::import_readers::arc_sidebar::load(&home.join("Library/Application Support/Arc"))
            .expect("the fixture sidebar");
    let ids: Vec<String> = sidebar
        .spaces
        .iter()
        .filter(|s| s.profile_id == "Default")
        .map(|s| s.id.clone())
        .collect();
    assert!(ids.len() >= 2, "{ids:?}");
    let plan = arc_plan(&[&ids[0], &ids[1]]);
    let read = read_plan_reading(
        &plan,
        Some(&home),
        &AtomicBool::new(false),
        None,
        false,
        &|| None,
    )
    .unwrap();
    let spaces = read[0].spaces.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(spaces.len(), 2);
    let app = coordinator(|_| {});
    let before = app.store().snapshot().profile_order.len();
    apply(&app, plan, read);
    let state = app.store().snapshot();
    assert_eq!(
        state.profile_order.len(),
        before + 1,
        "the second space gets its own profile"
    );
    let rows = state
        .tabs
        .values()
        .filter(|t| t.pin == Some(ardia_state::model::TabPin::Row))
        .count();
    assert!(rows > 0, "pinned tabs come over as pinned rows");
    assert!(state.groups.values().any(|g| g.name == "Imported"));
    let tabs = app
        .import_progress()
        .unwrap()
        .stage("tabs")
        .cloned()
        .unwrap();
    assert_eq!(tabs.state, StageState::Done);
    assert!(tabs.done > 0);

    let one = arc_plan(&[&ids[0]]);
    let read = read_plan_reading(
        &one,
        Some(&home),
        &AtomicBool::new(false),
        None,
        false,
        &|| None,
    )
    .unwrap();
    assert_eq!(read[0].spaces.as_ref().unwrap().as_ref().unwrap().len(), 1);
}

#[test]
fn the_arc_folder_keeps_every_part_of_a_nested_profile_id() {
    let arc = PathBuf::from("arc-root");
    let mut plan = arc_plan(&[]);
    for id in ["Default", "Nested/Profile 1"] {
        plan.profiles[0].id = id.to_owned();
        plan.profiles[0].path = arc.join("User Data").join(id).display().to_string();
        assert_eq!(arc_folder_of_plan(&plan, None), Some(arc.clone()), "{id}");
    }
    plan.profiles[0].id = "Nested/Profile 1".to_owned();
    plan.profiles[0].path = arc.join("User Data/Other").display().to_string();
    assert_eq!(arc_folder_of_plan(&plan, None), None);
}

#[test]
fn arc_on_windows_reads_its_sidebar_and_extras_from_the_store_package() {
    use crate::import_readers::{WINDOWS_ARC_FOLDER, copy_tree};
    let windows = tempfile::tempdir().unwrap();
    let arc = windows.path().join(WINDOWS_ARC_FOLDER);
    copy_tree(&fixture("home/Library/Application Support/Arc"), &arc);
    let ids: Vec<String> = crate::import_readers::arc_sidebar::load(&arc)
        .expect("the copied sidebar")
        .spaces
        .into_iter()
        .filter(|s| s.profile_id == "Default")
        .map(|s| s.id)
        .collect();
    let mut plan = arc_plan(&[&ids[0]]);
    plan.profiles[0].path = arc.join("User Data/Default").display().to_string();
    plan.kinds
        .extend(["favorites", "linkRules", "archive"].map(str::to_owned));
    let elsewhere = tempfile::tempdir().unwrap();
    for home in [Some(elsewhere.path()), None] {
        let read =
            read_plan_reading(&plan, home, &AtomicBool::new(false), None, false, &|| None).unwrap();
        let spaces = read[0].spaces.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(spaces.len(), 1);
        assert!(spaces[0].pinned_count() > 0);
        assert!(matches!(read[0].arc_routing, Some(Ok(_))));
        assert!(matches!(read[0].arc_archive, Some(Ok(_))));
    }
}

#[test]
fn chrome_import_skips_empty_windows_and_respects_tab_sharing() {
    for shared in [false, true] {
        let app = coordinator(|_| {});
        app.dispatch_quietly(ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new()
                .set("shareTabsAcrossWindows", shared),
            from_sync: false,
        })
        .unwrap();
        let tabs = [
            "chrome://newtab/",
            "https://a.example/",
            "file:///local",
            "https://b.example/",
        ]
        .into_iter()
        .enumerate()
        .map(|(window_index, url)| ImportedTab {
            window_index,
            url: url.to_owned(),
            ..ImportedTab::default()
        })
        .collect();
        apply(
            &app,
            chrome_plan(&["tabs"]),
            vec![ReadProfile {
                tabs: Some(Ok(tabs)),
                ..ReadProfile::default()
            }],
        );
        assert_eq!(
            app.store().snapshot().window_order.len(),
            if shared { 1 } else { 2 }
        );
        assert_eq!(
            app.import_progress().unwrap().stage("tabs").unwrap().done,
            2
        );
    }
}

#[test]
fn chrome_selects_the_mirrored_pin_in_the_new_window() {
    let app = coordinator(|_| {});
    let tabs = (0..2)
        .flat_map(|window_index| {
            [
                ImportedTab {
                    window_index,
                    url: "https://pin.example/".into(),
                    pinned: true,
                    active: window_index == 1,
                    ..ImportedTab::default()
                },
                ImportedTab {
                    window_index,
                    url: format!("https://example.com/{window_index}"),
                    active: window_index == 0,
                    ..ImportedTab::default()
                },
            ]
        })
        .collect();
    apply(
        &app,
        chrome_plan(&["tabs"]),
        vec![ReadProfile {
            tabs: Some(Ok(tabs)),
            ..ReadProfile::default()
        }],
    );
    let state = app.store().snapshot();
    assert_eq!(state.window_order.len(), 2);
    let window = &state.windows[&state.window_order[1]];
    assert_eq!(window.tab_ids.len(), 2);
    let active = &window.active_tab_ids[&window.profile_id];
    assert_eq!(state.tabs[active].url, "https://pin.example/");
    assert!(state.tabs[active].is_pinned());
    assert_eq!(
        app.import_progress().unwrap().stage("tabs").unwrap().done,
        3
    );
}

#[test]
fn chrome_import_keeps_a_hundred_tabs_in_five_windows() {
    let app = coordinator(|_| {});
    let original = main_window(&app);
    let tabs = (0..5)
        .flat_map(|window_index| {
            (0..20).map(move |index| ImportedTab {
                url: if index == 0 {
                    "https://shared.example/".into()
                } else {
                    format!("https://example.com/{window_index}/{index}")
                },
                window_index,
                active: index == 7,
                ..ImportedTab::default()
            })
        })
        .collect::<Vec<_>>();
    for _ in 0..2 {
        apply(
            &app,
            chrome_plan(&["tabs"]),
            vec![ReadProfile {
                tabs: Some(Ok(tabs.clone())),
                ..ReadProfile::default()
            }],
        );
        let state = app.store().snapshot();
        assert_eq!(state.window_order.len(), 5);
        assert_eq!(state.window_order[0], original);
        for (index, id) in state.window_order.iter().enumerate() {
            let window = &state.windows[id];
            let urls = window
                .tab_ids
                .iter()
                .map(|id| state.tabs[id].url.as_str())
                .filter(|url| !url.is_empty())
                .collect::<Vec<_>>();
            let expected = &tabs[index * 20..][..20];
            assert_eq!(
                urls,
                expected.iter().map(|t| t.url.as_str()).collect::<Vec<_>>()
            );
            if index != 0 {
                assert_eq!(window.tab_ids.len(), 20);
                let active = &window.active_tab_ids[&window.profile_id];
                assert_eq!(state.tabs[active].url, expected[7].url);
            }
        }
    }
}

#[test]
fn chromium_sessions_bring_open_tabs() {
    let plan = chrome_plan(&["tabs"]);
    let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
    let tabs = read[0].tabs.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(tabs.len(), 5);
    let app = coordinator(|_| {});
    apply(&app, plan, read);
    let stage = app
        .import_progress()
        .unwrap()
        .stage("tabs")
        .cloned()
        .unwrap();
    assert_eq!(stage.state, StageState::Done);
    assert_eq!(stage.done, 5);
    let state = app.store().snapshot();
    assert_eq!(state.window_order.len(), 2);
    assert_eq!(state.groups.len(), 1);
    let group = state.groups.values().next().unwrap();
    assert_eq!(group.name, "Research");
    assert_eq!(group.color, Some(ardia_state::groups::GroupColor::Green));
    assert!(group.collapsed);
    assert_eq!(group.window_id, state.window_order[0]);
    assert_eq!(group.tab_ids.len(), 1);
    assert_eq!(
        state.tabs[&group.tab_ids[0]].url,
        "https://docs.example.com/"
    );
}

#[test]
fn chrome_reimport_extends_the_same_group_in_its_original_window() {
    let app = coordinator(|_| {});
    let read = |count| ReadProfile {
        tabs: Some(Ok((0..count)
            .map(|index| ImportedTab {
                url: format!("https://example.com/{index}"),
                group_id: Some(if index == 0 { "a" } else { "b" }.into()),
                window_index: if index == 0 { 0 } else { 1 },
                ..ImportedTab::default()
            })
            .collect())),
        tab_groups: ["a", "b"]
            .map(|id| ImportedTabGroup {
                id: id.into(),
                title: "Work".into(),
                color: "blue".into(),
                collapsed: false,
            })
            .into(),
        ..ReadProfile::default()
    };
    apply(&app, chrome_plan(&["tabs"]), vec![read(2)]);
    let before = app.store().snapshot();
    let original = before
        .groups
        .values()
        .find(|g| before.tabs[&g.tab_ids[0]].url.ends_with("/1"))
        .unwrap();
    for _ in 0..2 {
        apply(&app, chrome_plan(&["tabs"]), vec![read(3)]);
        let state = app.store().snapshot();
        assert_eq!(state.groups.len(), 2);
        assert_eq!(state.window_order.len(), 2);
        let group = &state.groups[&original.id];
        assert_eq!(group.window_id, original.window_id);
        assert_eq!(group.tab_ids.len(), 2);
        assert_eq!(group.tab_ids[0], original.tab_ids[0]);
        assert_eq!(state.tabs[&group.tab_ids[1]].url, "https://example.com/2");
    }
}

#[test]
fn chrome_groups_keep_loose_tabs_in_place_and_do_not_merge_by_name() {
    let app = coordinator(|_| {});
    let tabs = [None, Some("a"), Some("a"), None, Some("b"), None]
        .into_iter()
        .enumerate()
        .map(|(index, group)| ImportedTab {
            url: format!("https://example.com/{index}"),
            group_id: group.map(str::to_owned),
            ..ImportedTab::default()
        })
        .collect::<Vec<_>>();
    let read = || ReadProfile {
        tabs: Some(Ok(tabs.clone())),
        tab_groups: ["a", "b"]
            .map(|id| ImportedTabGroup {
                id: id.to_owned(),
                title: "Work".into(),
                color: "blue".into(),
                collapsed: false,
            })
            .into(),
        ..ReadProfile::default()
    };
    for _ in 0..2 {
        apply(&app, chrome_plan(&["tabs"]), vec![read()]);
        let state = app.store().snapshot();
        assert_eq!(state.window_order.len(), 1);
        let window = &state.windows[&state.window_order[0]];
        let ids = window
            .tab_ids
            .iter()
            .filter(|id| !state.tabs[*id].url.is_empty())
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(ids.len(), tabs.len());
        for (id, tab) in ids.iter().zip(&tabs) {
            assert_eq!(state.tabs[id].url, tab.url);
        }
        assert_eq!(state.groups.len(), 2);
        for members in [&ids[1..3], &ids[4..5]] {
            assert!(
                state.groups.values().any(|group| group.name == "Work"
                    && group.tab_ids == members
                    && !group.collapsed)
            );
        }
    }
}

#[cfg(target_os = "macos")]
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

#[test]
fn dia_asks_dia_for_open_and_pinned_tabs_and_keeps_folderless_profiles() {
    use crate::import_readers::dia_tabs;
    let windows: Vec<dia_tabs::ScriptWindow> =
        serde_json::from_slice(&std::fs::read(fixture("dia/applescript-windows.json")).unwrap())
            .unwrap();
    let result = dia_tabs::build(&windows);
    let user_data = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(user_data.path().join("Default")).unwrap();
    std::fs::write(user_data.path().join("Default/Preferences"), "{}").unwrap();
    std::fs::write(
        user_data.path().join("Local State"),
        r#"{"profile":{"info_cache":{"Default":{"name":"Personal"}}}}"#,
    )
    .unwrap();
    let plan = ImportPlan {
        source_id: "dia".into(),
        source_name: "Dia".into(),
        profiles: vec![ImportBrowserProfile {
            id: "Default".into(),
            name: "Personal".into(),
            path: user_data.path().join("Default").display().to_string(),
            is_default: true,
            ..Default::default()
        }],
        kinds: vec!["tabs".into(), "pinnedTabs".into()],
        ..Default::default()
    };
    let read = read_plan_reading(&plan, None, &AtomicBool::new(false), None, true, &|| {
        Some(Ok(result.clone()))
    })
    .unwrap();
    let personal = read[0].tabs.as_ref().unwrap().as_ref().unwrap();
    assert!(personal.iter().any(|t| t.pinned));
    assert!(personal.iter().any(|t| !t.pinned));
    assert_eq!(
        read.len(),
        2,
        "Dia's Work profile has no folder and comes over as a new profile"
    );
    assert_eq!(read[1].name, "Work");
    let refused = read_plan_reading(&plan, None, &AtomicBool::new(false), None, true, &|| {
        Some(Err(format!("{DIA_NOT_BROUGHT} Dia didn't answer.")))
    })
    .unwrap();
    assert!(refused[0].tabs.as_ref().unwrap().is_err());
}

#[cfg(target_os = "macos")]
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

#[cfg(target_os = "macos")]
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

#[cfg(target_os = "macos")]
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

fn dia_group(title: &str, urls: &[&str]) -> PinNode {
    PinNode {
        title: title.into(),
        children: urls
            .iter()
            .map(|url| PinNode {
                title: (*url).into(),
                url: Some((*url).into()),
                ..PinNode::default()
            })
            .collect(),
        ..PinNode::default()
    }
}

fn dia_profile_read(name: &str, folder: &str, groups: Vec<PinNode>) -> ReadProfile {
    ReadProfile {
        name: name.into(),
        dia_spaces: Some((
            vec![SpaceSuggestion {
                id: format!("dia-{folder}"),
                name: "Space 1".into(),
                profile_id: folder.into(),
                open_groups: groups,
                ..SpaceSuggestion::default()
            }],
            Some(format!("dia-{folder}")),
        )),
        dia: DiaOutcome {
            source: true,
            file: true,
            ..DiaOutcome::default()
        },
        ..ReadProfile::default()
    }
}

fn group_urls(
    state: &ardia_state::BrowserState,
    group: &ardia_state::groups::TabGroup,
) -> Vec<String> {
    group
        .tab_ids
        .iter()
        .filter_map(|id| state.tabs.get(id))
        .map(|t| t.url.clone())
        .collect()
}

fn import_replacing_on_ask(
    app: &AppCoordinator,
    plan: ImportPlan,
    read: Vec<ReadProfile>,
    mut while_asked: impl FnMut(&AppCoordinator),
) -> usize {
    app.hold_confirmations();
    let run = app.begin_import(
        &plan.source_name,
        stages_for(&ImportRequest {
            source: plan.source_id.clone(),
            data: plan.kinds.clone(),
        }),
    );
    app.apply_import_after_asking(
        run,
        Arc::new(AtomicBool::new(false)),
        plan,
        Ok(read),
        ardia_telemetry::consent_now(),
    );
    let mut asked = 0;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !app.import_progress().is_some_and(|p| p.finished) {
        assert!(std::time::Instant::now() < deadline, "the import finishes");
        if app.held_confirmations() > 0 {
            asked += app.held_confirmations();
            while_asked(app);
            app.answer_held_confirmations(cfg!(target_os = "linux"));
            app.hold_confirmations();
        }
        app.pump();
        app.poll_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    asked
}

fn group_home(state: &ardia_state::BrowserState, name: &str) -> ProfileId {
    state
        .groups
        .values()
        .find(|g| g.name == name)
        .map(|g| g.profile_id.clone())
        .unwrap_or_else(|| panic!("the {name} group came over"))
}

fn dia_tabs_into(target: Option<ProfileId>) -> ImportPlan {
    ImportPlan {
        source_id: "dia".into(),
        source_name: "Dia".into(),
        kinds: vec!["tabs".into(), "pinnedTabs".into()],
        target,
        ..ImportPlan::default()
    }
}

fn made_profile(app: &AppCoordinator, name: &str) -> ProfileId {
    app.dispatch_action(ardia_state::Action::CreateProfile {
        name: name.into(),
        color: None,
        icon: None,
    })
    .unwrap()
    .profile
    .expect("a new profile")
}

fn main_window(app: &AppCoordinator) -> ardia_state::WindowId {
    let state = app.store().snapshot();
    state
        .focus_order
        .iter()
        .find(|id| {
            state
                .window(id.as_str())
                .is_some_and(|w| w.kind == ardia_state::windows::WindowKind::Main)
        })
        .cloned()
        .expect("a main window")
}

fn alpha_then_work() -> Vec<ReadProfile> {
    vec![
        dia_profile_read(
            "Alpha",
            "Default",
            vec![dia_group("Studio", &["https://studio.example/"])],
        ),
        dia_profile_read(
            "Work",
            "Profile 1",
            vec![dia_group("Desk", &["https://desk.example/"])],
        ),
    ]
}

#[test]
fn switching_profiles_while_asked_keeps_the_profile_the_import_fills_first() {
    let _serial = crate::telemetry::test_client::serial();
    let app = coordinator(|_| {});
    let starter = app.store().snapshot().last_active_profile();
    let work = made_profile(&app, "Work");
    let window = main_window(&app);
    let asked = import_replacing_on_ask(&app, dia_tabs_into(None), alpha_then_work(), |app| {
        app.dispatch_action(ardia_state::Action::SwitchProfile {
            window: window.clone(),
            profile: work.clone(),
        })
        .unwrap();
        assert_eq!(app.store().snapshot().last_active_profile(), work);
    });
    assert_eq!(asked, 1, "Dia's Work asks about Ardia's Work");
    let state = app.store().snapshot();
    assert_eq!(group_home(&state, "Studio"), starter);
    assert_eq!(group_home(&state, "Desk"), work);
}

#[test]
fn a_first_profile_deleted_while_asked_hands_over_without_merging() {
    let _serial = crate::telemetry::test_client::serial();
    let app = coordinator(|_| {});
    let starter = app.store().snapshot().last_active_profile();
    let work = made_profile(&app, "Work");
    let window = main_window(&app);
    let asked = import_replacing_on_ask(&app, dia_tabs_into(None), alpha_then_work(), |app| {
        app.dispatch_action(ardia_state::Action::SwitchProfile {
            window: window.clone(),
            profile: work.clone(),
        })
        .unwrap();
        app.dispatch_action(ardia_state::Action::DeleteProfile {
            profile: starter.clone(),
        })
        .unwrap();
    });
    assert_eq!(asked, 1);
    let state = app.store().snapshot();
    assert_eq!(group_home(&state, "Studio"), work);
    let desk = group_home(&state, "Desk");
    assert_ne!(
        desk, work,
        "Dia's Work doesn't merge into the profile filled first"
    );
    assert!(state.profile(desk.as_str()).is_some());
}

#[test]
fn importing_again_into_the_starter_offers_the_imported_profile_of_the_same_name() {
    let _serial = crate::telemetry::test_client::serial();
    let app = coordinator(|_| {});
    let starter = app.store().snapshot().profile_order[0].clone();
    let taken = app
        .store()
        .snapshot()
        .profile(starter.as_str())
        .unwrap()
        .name
        .clone();
    let imported = made_profile(&app, &taken);
    let read = vec![
        dia_profile_read(
            "Work",
            "Default",
            vec![dia_group("Inbox", &["https://mail.example/"])],
        ),
        dia_profile_read(
            &taken,
            "Profile 1",
            vec![dia_group("Reading", &["https://one.example/"])],
        ),
    ];
    let asked = import_replacing_on_ask(&app, dia_tabs_into(Some(starter.clone())), read, |_| {});
    assert_eq!(asked, 1, "the imported {taken} is offered for replacing");
    let state = app.store().snapshot();
    assert_eq!(group_home(&state, "Inbox"), starter);
    assert_eq!(group_home(&state, "Reading"), imported);
    assert_eq!(state.profile_order.len(), 2, "no third profile is made");
}

#[test]
fn two_dia_profiles_land_in_two_profiles_with_their_groups_whole() {
    let _serial = crate::telemetry::test_client::serial();
    let app = coordinator(|_| {});
    let starter = app.store().snapshot().profile_order.clone();
    assert_eq!(starter.len(), 1);
    assert_eq!(
        app.store()
            .snapshot()
            .profile(starter[0].as_str())
            .unwrap()
            .name,
        "Personal"
    );
    let plan = ImportPlan {
        source_id: "dia".into(),
        source_name: "Dia".into(),
        kinds: vec!["tabs".into(), "pinnedTabs".into()],
        target: Some(starter[0].clone()),
        ..ImportPlan::default()
    };
    let read = vec![
        dia_profile_read(
            "Work",
            "Default",
            vec![
                dia_group(
                    "Inbox",
                    &[
                        "https://mail.example/",
                        "https://calendar.example/",
                        "https://docs.example/",
                    ],
                ),
                dia_group("Launch", &["https://tracker.example/"]),
            ],
        ),
        dia_profile_read(
            "Personal",
            "Profile 1",
            vec![
                dia_group(
                    "Reading",
                    &[
                        "https://one.example/",
                        "https://two.example/",
                        "https://three.example/",
                    ],
                ),
                dia_group("Trips", &["https://mail.example/", "https://maps.example/"]),
            ],
        ),
    ];
    import_replacing_on_ask(&app, plan, read, |_| {});
    let state = app.store().snapshot();
    let work = group_home(&state, "Inbox");
    let personal = group_home(&state, "Reading");
    assert_ne!(
        work, personal,
        "Dia's Work and Personal profiles stay apart in Ardia"
    );
    let groups_of = |profile: &ProfileId| {
        let mut found: Vec<(String, Vec<String>)> = state
            .groups
            .values()
            .filter(|g| &g.profile_id == profile)
            .map(|g| (g.name.clone(), group_urls(&state, g)))
            .collect();
        found.sort();
        found
    };
    let owned = |urls: &[&str]| urls.iter().map(|u| (*u).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        groups_of(&work),
        vec![
            (
                "Inbox".to_owned(),
                owned(&[
                    "https://mail.example/",
                    "https://calendar.example/",
                    "https://docs.example/",
                ])
            ),
            ("Launch".to_owned(), owned(&["https://tracker.example/"])),
        ]
    );
    assert_eq!(
        groups_of(&personal),
        vec![
            (
                "Reading".to_owned(),
                owned(&[
                    "https://one.example/",
                    "https://two.example/",
                    "https://three.example/",
                ])
            ),
            (
                "Trips".to_owned(),
                owned(&["https://mail.example/", "https://maps.example/"])
            ),
        ]
    );
}

#[test]
fn watched_folder_import_delivers_once() {
    use crate::plugins::v3::host::browser::{TabEvent, TabWatch};
    use std::sync::atomic::AtomicUsize;

    let app = coordinator(|_| {});
    let store = app.store();
    let state = store.snapshot();
    let profile = state.last_active_profile();
    let mut watch = TabWatch::default();
    watch.prime(&state, false);
    let watch = parking_lot::Mutex::new(watch);
    let counts = Arc::new((AtomicUsize::new(0), AtomicUsize::new(0)));
    let observed = counts.clone();
    let _subscription = store.subscribe(
        ardia_state::Interest::Topics(ardia_state::Topics::ALL),
        move |update| {
            observed.0.fetch_add(1, Ordering::Relaxed);
            let events = watch.lock().changes(&update.state, false);
            observed.1.fetch_add(
                events
                    .iter()
                    .filter(|e| matches!(e, TabEvent::Opened(_)))
                    .count(),
                Ordering::Relaxed,
            );
        },
    );
    let folder = PinNode {
        title: "Root".into(),
        children: (0..5)
            .map(|i| PinNode {
                title: format!("Folder {i}"),
                children: (0..200)
                    .map(|j| PinNode {
                        title: format!("Link {j}"),
                        url: Some(format!("https://example.org/{i}/{j}")),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let result = app.import_folder_tree(&profile, &folder, true, &mut 0);
    assert_eq!(result, (1000, 6));
    assert_eq!(counts.1.load(Ordering::Relaxed), 1000);
    assert_eq!(counts.0.load(Ordering::Relaxed), 1);
    let state = store.snapshot();
    let root = state.groups.values().find(|g| g.name == "Root").unwrap();
    assert_eq!(root.tab_ids.len(), 1000);
    assert!(state.groups.values().all(|g| g.pinned
        && g.collapsed
        && (g.id == root.id || g.parent_id.as_ref() == Some(&root.id))));
}

#[test]
fn nested_pinned_folders_keep_their_parents() {
    let space = SpaceSuggestion {
        id: "s".into(),
        name: "S".into(),
        pinned: vec![PinNode {
            title: "Outer".into(),
            children: vec![
                PinNode {
                    title: "A".into(),
                    url: Some("https://a.example/".into()),
                    ..PinNode::default()
                },
                PinNode {
                    title: "Inner".into(),
                    children: vec![PinNode {
                        title: "B".into(),
                        url: Some("https://b.example/".into()),
                        ..PinNode::default()
                    }],
                    ..PinNode::default()
                },
            ],
            ..PinNode::default()
        }],
        ..SpaceSuggestion::default()
    };
    let app = coordinator(|_| {});
    let profile = app.store().snapshot().last_active_profile();
    let (tabs, _) = app.import_space(&profile, &space);
    assert_eq!(tabs, 2);
    let state = app.store().snapshot();
    let outer = state.groups.values().find(|g| g.name == "Outer").unwrap();
    let inner = state.groups.values().find(|g| g.name == "Inner").unwrap();
    assert!(outer.pinned);
    assert_eq!(inner.parent_id.as_ref(), Some(&outer.id));
    assert_eq!(inner.tab_ids.len(), 1);
}

#[test]
fn arc_rules_archive_and_theme_come_over() {
    let home = fixture("home");
    let mut plan = arc_plan(&[]);
    plan.kinds = vec![
        "tabs".into(),
        "spaces".into(),
        "pinnedTabs".into(),
        "linkRules".into(),
        "archive".into(),
    ];
    let read = read_plan_reading(
        &plan,
        Some(&home),
        &AtomicBool::new(false),
        None,
        false,
        &|| None,
    )
    .unwrap();
    assert!(read[0].arc_routing.as_ref().is_some_and(Result::is_ok));
    assert!(read[0].arc_archive.as_ref().is_some_and(Result::is_ok));
    let app = coordinator(|_| {});
    apply(&app, plan, read);
    let state = app.store().snapshot();
    assert!(
        state
            .air_traffic
            .rules
            .iter()
            .any(|r| r.id.as_str().starts_with("arc-R-"))
    );
    assert!(
        state
            .profile_order
            .iter()
            .filter_map(|id| state.profile(id.as_str()))
            .any(|p| p.theme.is_some()),
        "an Arc space's theme becomes its profile's theme"
    );
    assert!(!state.closed.cleaned_tabs.is_empty());
    let progress = app.import_progress().unwrap();
    assert!(progress.stage("linkRules").is_some_and(|s| s.done > 0));
    assert!(progress.stage("archive").is_some_and(|s| s.done > 0));
}

#[cfg(target_os = "macos")]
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
fn favicons_are_stored_for_the_pages_that_came_over() {
    use std::sync::atomic::AtomicUsize;
    let stored = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&stored);
    let app = coordinator(move |engine| {
        engine.set_service_handler("ac_favicons_set", move |_, _| {
            seen.fetch_add(1, Ordering::SeqCst);
            Ok(json!({ "stored": true }))
        });
    });
    let read = vec![ReadProfile {
        tabs: Some(Ok(vec![ImportedTab {
            url: "https://a.example/".into(),
            ..ImportedTab::default()
        }])),
        favicons: vec![
            ImportedFavicon {
                page: "https://a.example/".into(),
                icon: "https://a.example/favicon.ico".into(),
                png: "iVBORw0KGgo=".into(),
            },
            ImportedFavicon {
                page: "https://other.example/".into(),
                icon: "https://other.example/favicon.ico".into(),
                png: "iVBORw0KGgo=".into(),
            },
        ],
        ..ReadProfile::default()
    }];
    apply(&app, chrome_plan(&["tabs"]), read);
    for _ in 0..50 {
        app.pump();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(stored.load(Ordering::SeqCst), 1);
}

fn counted(consent: Option<&ardia_telemetry::Consent>, field: &str) -> u64 {
    ardia_telemetry::counts::take(consent)
        .get(field)
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

#[test]
fn an_import_started_while_sharing_was_off_is_not_counted_once_sharing_is_on() {
    let started = crate::telemetry::test_client::start(false);
    let began = ardia_telemetry::consent_now();
    assert!(began.is_none());
    started
        .client
        .set_sharing(true, ardia_telemetry::SharingSource::Settings, None);
    let now = ardia_telemetry::consent_now();
    ardia_telemetry::counts::take(now.as_ref());
    let app = coordinator(|engine| {
        engine.set_service_handler("ac_history_import", |_, _| {
            Err(ardia_engine::EngineError::Failed("disk full".into()))
        });
    });
    apply_under(&app, chrome_plan(&["history"]), history_read(3), began);
    let taken = ardia_telemetry::counts::take(now.as_ref());
    for field in [
        "import_runs",
        "import_kinds_failed",
        "import_history_batches",
        "import_history_batches_failed",
    ] {
        assert!(
            taken.get(field).is_none(),
            "{field} counted under the later period"
        );
    }
    apply_under(
        &app,
        chrome_plan(&["history"]),
        history_read(3),
        now.clone(),
    );
    assert_eq!(counted(now.as_ref(), "import_runs"), 1);
}

#[test]
fn only_the_site_icons_the_engine_saved_are_counted() {
    let _started = crate::telemetry::test_client::start(true);
    let app = coordinator(|engine| {
        engine.set_service_handler("ac_favicons_set", |_, args| {
            if args["page"] == "https://a.example/" {
                Ok(json!({ "stored": true }))
            } else if args["page"] == "https://c.example/" {
                Ok(json!({ "stored": false }))
            } else {
                Err(ardia_engine::EngineError::Failed("disk full".into()))
            }
        });
    });
    let tab = |url: &str| ImportedTab {
        url: url.into(),
        ..ImportedTab::default()
    };
    let icon = |page: &str| ImportedFavicon {
        page: page.into(),
        icon: format!("{page}favicon.ico"),
        png: "iVBORw0KGgo=".into(),
    };
    let read = vec![ReadProfile {
        tabs: Some(Ok(vec![
            tab("https://a.example/"),
            tab("https://b.example/"),
            tab("https://c.example/"),
        ])),
        favicons: vec![
            icon("https://a.example/"),
            icon("https://b.example/"),
            icon("https://c.example/"),
        ],
        ..ReadProfile::default()
    }];
    let now = ardia_telemetry::consent_now();
    ardia_telemetry::counts::take(now.as_ref());
    apply_under(&app, chrome_plan(&["tabs"]), read, now.clone());
    for _ in 0..50 {
        app.pump();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(counted(now.as_ref(), "import_favicons_stored"), 1);
}

#[test]
fn notes_reach_the_done_step() {
    let app = coordinator(|_| {});
    let read = vec![ReadProfile {
        notes: vec!["left behind".into(), "left behind".into()],
        ..ReadProfile::default()
    }];
    apply(&app, chrome_plan(&["bookmarks"]), read);
    assert_eq!(
        app.import_progress().unwrap().notes,
        vec!["left behind".to_owned()]
    );
}

const EVERY_CHROMIUM_FILE_KIND: [&str; 7] = [
    "bookmarks",
    "history",
    "tabs",
    "passwords",
    "cookies",
    "autofill",
    "extensions",
];

fn chrome_fixture_key() -> crate::import_readers::chromium_secrets::Key {
    let secrets: Value =
        serde_json::from_slice(&std::fs::read(fixture("secrets.json")).unwrap()).unwrap();
    crate::import_readers::chromium_secrets::derive_key(
        secrets["chromiumSafeStorageSecret"]
            .as_str()
            .unwrap()
            .as_bytes(),
    )
}

fn chrome_user_data(root: &Path, full: bool, bare: usize) -> Vec<ImportBrowserProfile> {
    let source = fixture("home/Library/Application Support/Google/Chrome/Default");
    if full {
        crate::import_readers::copy_tree(&source, &root.join("Default"));
    }
    for n in 1..=bare {
        let dir = root.join(format!("Profile {n}"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(source.join("Preferences"), dir.join("Preferences")).unwrap();
    }
    let chrome = crate::import::definition("chrome").unwrap();
    crate::import::chromium_profiles(chrome, root)
}

fn chrome_plan_for(profiles: Vec<ImportBrowserProfile>, kinds: &[&str]) -> ImportPlan {
    ImportPlan {
        source_id: "chrome".into(),
        source_name: "Chrome".into(),
        profiles,
        kinds: kinds.iter().map(|k| (*k).to_owned()).collect(),
        ..Default::default()
    }
}

fn read_chrome(plan: &ImportPlan) -> Vec<ReadProfile> {
    read_plan_with(
        plan,
        None,
        &AtomicBool::new(false),
        Some(chrome_fixture_key()),
    )
    .unwrap()
}

fn kinds_read(read: &ReadProfile) -> Vec<(&'static str, Option<bool>)> {
    vec![
        ("bookmarks", read.bookmarks.as_ref().map(Result::is_ok)),
        ("history", read.history.as_ref().map(Result::is_ok)),
        ("tabs", read.tabs.as_ref().map(Result::is_ok)),
        ("passwords", read.passwords.as_ref().map(Result::is_ok)),
        ("cookies", read.cookies.as_ref().map(Result::is_ok)),
        ("autofill", read.autofill.as_ref().map(Result::is_ok)),
    ]
}

fn stage_states(app: &AppCoordinator) -> Vec<(String, StageState)> {
    app.import_progress()
        .unwrap()
        .stages
        .iter()
        .map(|stage| (stage.key.clone(), stage.state.clone()))
        .collect()
}

fn history_lands() -> Arc<AppCoordinator> {
    coordinator(|engine| {
        engine.set_service_handler("ac_history_import", |_, _| Ok(json!({ "ok": true })));
    })
}

#[test]
fn profiles_without_a_kinds_files_are_skipped_while_the_full_profile_reads_everything() {
    let root = tempfile::tempdir().unwrap();
    let profiles = chrome_user_data(root.path(), true, 2);
    assert_eq!(profiles.len(), 3);
    let plan = chrome_plan_for(profiles, &EVERY_CHROMIUM_FILE_KIND);
    let read = read_chrome(&plan);
    assert_eq!(read.len(), 3);
    let full = read.iter().find(|r| r.name == "Default").unwrap();
    for (kind, found) in kinds_read(full) {
        assert_eq!(found, Some(true), "the full profile reads {kind}");
    }
    for bare in read.iter().filter(|r| r.name != "Default") {
        for (kind, found) in kinds_read(bare) {
            assert_eq!(found, None, "{} has no {kind} to read", bare.name);
        }
        assert!(bare.extensions.is_some());
    }
}

#[test]
fn a_selected_profile_without_bookmarks_or_history_leaves_those_stages_done() {
    let root = tempfile::tempdir().unwrap();
    let plan = chrome_plan_for(
        chrome_user_data(root.path(), true, 1),
        &["bookmarks", "history", "tabs", "extensions"],
    );
    let read = read_chrome(&plan);
    let app = history_lands();
    apply(&app, plan, read);
    for (kind, state) in stage_states(&app) {
        assert_eq!(state, StageState::Done, "{kind} isn't failed");
    }
    let progress = app.import_progress().unwrap();
    assert!(progress.stage("bookmarks").unwrap().done > 0);
    assert!(progress.stage("history").unwrap().done > 0);
    assert!(progress.stage("tabs").unwrap().done > 0);
}

#[test]
fn every_selected_profile_without_a_kind_imports_nothing_and_fails_nothing() {
    let root = tempfile::tempdir().unwrap();
    let plan = chrome_plan_for(
        chrome_user_data(root.path(), false, 2),
        &EVERY_CHROMIUM_FILE_KIND,
    );
    let read = read_chrome(&plan);
    assert_eq!(read.len(), 2);
    for profile in &read {
        for (kind, found) in kinds_read(profile) {
            assert_eq!(found, None, "{} has no {kind} to read", profile.name);
        }
    }
    let app = coordinator(|_| {});
    apply(&app, plan, read);
    for (kind, state) in stage_states(&app) {
        assert_eq!(state, StageState::Done, "{kind} isn't failed");
    }
    let progress = app.import_progress().unwrap();
    assert!(
        progress
            .stages
            .iter()
            .filter(|stage| stage.key != "extensions")
            .all(|stage| stage.done == 0)
    );
}

#[test]
fn a_profile_with_corrupt_files_still_fails_beside_one_without_them() {
    let root = tempfile::tempdir().unwrap();
    chrome_user_data(root.path(), true, 2);
    let broken = root.path().join("Profile 2");
    std::fs::write(broken.join("Bookmarks"), b"{not json").unwrap();
    std::fs::write(broken.join("History"), b"not a database").unwrap();
    std::fs::write(broken.join("Login Data"), b"not a database").unwrap();
    std::fs::write(broken.join("Cookies"), b"not a database").unwrap();
    std::fs::write(broken.join("Web Data"), b"not a database").unwrap();
    let chrome = crate::import::definition("chrome").unwrap();
    let mut profiles = crate::import::chromium_profiles(chrome, root.path());
    profiles.retain(|p| p.id != "Default");
    let plan = chrome_plan_for(profiles, &EVERY_CHROMIUM_FILE_KIND);
    let read = read_chrome(&plan);
    let broken_name = plan
        .profiles
        .iter()
        .find(|p| p.id == "Profile 2")
        .map(|p| p.name.clone())
        .unwrap();
    let bare = read.iter().find(|r| r.name != broken_name).unwrap();
    for (kind, found) in kinds_read(bare) {
        assert_eq!(found, None, "the bare profile has no {kind} to read");
    }
    let corrupt = read.iter().find(|r| r.name == broken_name).unwrap();
    for (kind, found) in kinds_read(corrupt) {
        if kind != "tabs" {
            assert_eq!(found, Some(false), "a corrupt {kind} file still fails");
        }
    }
    let app = history_lands();
    apply(&app, plan, read);
    let failed: Vec<String> = stage_states(&app)
        .into_iter()
        .filter(|(_, state)| matches!(state, StageState::Failed(_)))
        .map(|(kind, _)| kind)
        .collect();
    assert_eq!(
        failed,
        ["bookmarks", "history", "passwords", "cookies", "autofill"]
    );
}

#[cfg(target_os = "macos")]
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

#[test]
fn a_selected_profile_whose_folder_is_gone_still_fails() {
    let root = tempfile::tempdir().unwrap();
    let mut profiles = chrome_user_data(root.path(), true, 0);
    profiles.push(ImportBrowserProfile {
        id: "Profile 9".into(),
        name: "Unmounted".into(),
        path: root.path().join("Profile 9").display().to_string(),
        ..ImportBrowserProfile::default()
    });
    let plan = chrome_plan_for(profiles, &["bookmarks", "history"]);
    let read = read_chrome(&plan);
    let gone = read.iter().find(|r| r.name == "Unmounted").unwrap();
    assert!(gone.bookmarks.as_ref().is_some_and(Result::is_err));
    assert!(gone.history.as_ref().is_some_and(Result::is_err));
    let app = history_lands();
    apply(&app, plan, read);
    let progress = app.import_progress().unwrap();
    for kind in ["bookmarks", "history"] {
        let stage = progress.stage(kind).unwrap();
        assert!(matches!(stage.state, StageState::Failed(_)), "{kind} fails");
        assert!(stage.done > 0, "the other profile's {kind} still land");
    }
}

#[cfg(unix)]
fn locked(dir: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o000)).unwrap();
    let shut = std::fs::read_dir(dir).is_err();
    if !shut {
        eprintln!(
            "skipped: {} stays readable with no permissions (running as root?)",
            dir.display()
        );
    }
    shut
}

#[cfg(unix)]
fn unlock(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
#[test]
fn only_a_confirmed_missing_file_counts_as_absent() {
    let root = tempfile::tempdir().unwrap();
    let shut = root.path().join("shut");
    std::fs::create_dir_all(&shut).unwrap();
    std::fs::write(shut.join("Bookmarks"), b"{}").unwrap();
    assert!(crate::import_readers::confirmed_absent(
        &root.path().join("missing")
    ));
    assert!(!crate::import_readers::confirmed_absent(
        &shut.join("Bookmarks")
    ));
    if !locked(&shut) {
        unlock(&shut);
        return;
    }
    let unreadable = !crate::import_readers::confirmed_absent(&shut.join("Bookmarks"));
    unlock(&shut);
    assert!(unreadable);
}

#[cfg(unix)]
#[test]
fn arc_rules_that_cant_be_inspected_fail_instead_of_being_skipped() {
    use crate::import_readers::arc_extras::ROUTING_FILE;
    let root = tempfile::tempdir().unwrap();
    let arc = root.path().join("Arc");
    std::fs::create_dir_all(&arc).unwrap();
    std::fs::copy(
        fixture("home/Library/Application Support/Arc").join(ROUTING_FILE),
        arc.join(ROUTING_FILE),
    )
    .unwrap();
    let mut plan = arc_plan(&[]);
    plan.profiles[0].path = arc.join("User Data/Default").display().to_string();
    plan.kinds = vec!["linkRules".into()];
    let mut found = ReadProfile::default();
    read::read_arc_extras(&plan, None, None, &mut found);
    assert!(found.arc_routing.as_ref().is_some_and(Result::is_ok));
    if !locked(&arc) {
        unlock(&arc);
        return;
    }
    let mut locked_out = ReadProfile::default();
    read::read_arc_extras(&plan, None, None, &mut locked_out);
    unlock(&arc);
    assert!(locked_out.arc_routing.as_ref().is_some_and(Result::is_err));
    std::fs::remove_file(arc.join(ROUTING_FILE)).unwrap();
    let mut gone = ReadProfile::default();
    read::read_arc_extras(&plan, None, None, &mut gone);
    assert!(gone.arc_routing.is_none());
}

#[cfg(unix)]
#[test]
fn an_unreadable_sessions_folder_fails_tabs_instead_of_skipping_them() {
    let root = tempfile::tempdir().unwrap();
    chrome_user_data(root.path(), true, 0);
    let sessions = root.path().join("Default/Sessions");
    if !locked(&sessions) {
        unlock(&sessions);
        return;
    }
    let chrome = crate::import::definition("chrome").unwrap();
    let profiles = crate::import::chromium_profiles(chrome, root.path());
    let listed = profiles[0].kinds.contains(&"tabs".to_owned());
    let read = read_chrome(&chrome_plan_for(profiles, &["tabs"]));
    unlock(&sessions);
    assert!(listed);
    let problem = read[0].tabs.as_ref().unwrap().as_ref().unwrap_err();
    assert!(problem.contains("Sessions"), "{problem}");
}

#[cfg(unix)]
#[test]
fn web_data_that_cant_be_inspected_fails_autofill_instead_of_reading_empty() {
    let root = tempfile::tempdir().unwrap();
    let profile = root.path().join("Default");
    std::fs::create_dir_all(&profile).unwrap();
    std::fs::write(profile.join("Web Data"), b"").unwrap();
    if !locked(&profile) {
        unlock(&profile);
        return;
    }
    let has = crate::import::chromium_has(&profile, "autofill");
    let loaded =
        crate::import_readers::chromium_autofill::load(&profile, None, &AtomicBool::new(false));
    unlock(&profile);
    assert!(has);
    let problem = loaded.err().unwrap();
    assert_ne!(
        problem,
        crate::import_readers::chromium_autofill::NO_AUTOFILL
    );
}

#[cfg(unix)]
#[test]
fn an_unreadable_firefox_session_store_fails_tabs_instead_of_skipping_them() {
    let profile = tempfile::tempdir().unwrap();
    let backups = profile.path().join("sessionstore-backups");
    std::fs::create_dir_all(&backups).unwrap();
    std::fs::write(backups.join("recovery.jsonlz4"), b"").unwrap();
    if !locked(&backups) {
        unlock(&backups);
        return;
    }
    let has = crate::import::firefox_has(profile.path(), "tabs");
    let loaded = crate::import_readers::firefox::load_session(profile.path());
    unlock(&backups);
    assert!(has);
    let problem = loaded.err().unwrap();
    assert!(problem.contains("sessionstore-backups"), "{problem}");
}

#[test]
fn a_file_that_appeared_after_the_picker_listed_the_profile_is_still_read() {
    let root = tempfile::tempdir().unwrap();
    let profiles = chrome_user_data(root.path(), false, 1);
    assert_eq!(profiles[0].kinds, vec!["extensions".to_owned()]);
    let source = fixture("home/Library/Application Support/Google/Chrome/Default");
    let work = root.path().join("Profile 1");
    for file in ["Bookmarks", "History"] {
        std::fs::copy(source.join(file), work.join(file)).unwrap();
    }
    let read = read_chrome(&chrome_plan_for(profiles, &["bookmarks", "history"]));
    assert!(read[0].bookmarks.as_ref().is_some_and(Result::is_ok));
    assert!(read[0].history.as_ref().is_some_and(Result::is_ok));
}

#[test]
fn a_zen_session_replaced_mid_read_is_no_session_but_a_corrupt_one_fails() {
    let profile = tempfile::tempdir().unwrap();
    let problem = || "zen-sessions.jsonlz4: No such file or directory".to_owned();
    assert_eq!(zen_session_failure(profile.path(), problem()), None);
    std::fs::write(profile.path().join("zen-sessions.jsonlz4"), b"corrupt").unwrap();
    assert_eq!(
        zen_session_failure(profile.path(), problem()),
        Some(Err(problem()))
    );
    let gone = profile.path().join("gone");
    assert_eq!(zen_session_failure(&gone, problem()), Some(Err(problem())));
    assert_eq!(
        zen_session_failure(
            profile.path(),
            crate::import_readers::zen::NO_SESSION.to_owned()
        ),
        None
    );
}

#[test]
fn a_corrupt_zen_session_fails_tabs_when_firefox_has_none() {
    let profile = tempfile::tempdir().unwrap();
    std::fs::write(
        profile.path().join("zen-sessions.jsonlz4"),
        b"not a session",
    )
    .unwrap();
    let plan = ImportPlan {
        source_id: "zen".into(),
        source_name: "Zen".into(),
        profiles: vec![ImportBrowserProfile {
            id: "zen1234.Default".into(),
            name: "Default".into(),
            path: profile.path().display().to_string(),
            ..ImportBrowserProfile::default()
        }],
        kinds: vec!["tabs".into(), "spaces".into(), "pinnedTabs".into()],
        ..Default::default()
    };
    let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
    assert!(read[0].tabs.as_ref().is_some_and(Result::is_err));
    std::fs::remove_file(profile.path().join("zen-sessions.jsonlz4")).unwrap();
    let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
    assert!(read[0].tabs.is_none());
}

#[test]
fn a_file_gone_between_the_check_and_the_read_skips_the_kind() {
    let present = std::cell::Cell::new(true);
    let gone = if_present(
        || present.get(),
        || {
            present.set(false);
            Err::<(), _>("Bookmarks not found".to_owned())
        },
    );
    assert!(gone.is_none());
    let broken = if_present(|| true, || Err::<(), _>("Bookmarks is corrupt".to_owned()));
    assert_eq!(broken, Some(Err("Bookmarks is corrupt".to_owned())));
    assert_eq!(if_present(|| false, || Ok::<_, String>(1)), None);
    assert_eq!(if_present(|| true, || Ok::<_, String>(1)), Some(Ok(1)));
}

#[test]
fn a_firefox_profile_without_places_cookies_or_a_session_is_skipped_for_them() {
    let root = fixture("home/Library/Application Support/Firefox");
    let firefox = crate::import::definition("firefox").unwrap();
    let profiles = crate::import::firefox_profiles(firefox, &root);
    assert_eq!(profiles.len(), 2);
    let plan = ImportPlan {
        source_id: "firefox".into(),
        source_name: "Firefox".into(),
        profiles,
        kinds: ["bookmarks", "history", "tabs", "passwords", "cookies"]
            .iter()
            .map(|k| (*k).to_owned())
            .collect(),
        ..Default::default()
    };
    let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
    let named = |default: bool| {
        let name = &plan
            .profiles
            .iter()
            .find(|p| p.is_default == default)
            .unwrap()
            .name;
        read.iter().find(|r| &r.name == name).unwrap()
    };
    let work = named(false);
    for (kind, found) in kinds_read(work) {
        match kind {
            "passwords" => assert!(found.is_some(), "the work profile reads passwords"),
            _ => assert_eq!(found, None, "the work profile has no {kind} to read"),
        }
    }
    for (kind, found) in kinds_read(named(true)) {
        if kind != "autofill" {
            assert_eq!(found, Some(true), "the default profile reads {kind}");
        }
    }
}
