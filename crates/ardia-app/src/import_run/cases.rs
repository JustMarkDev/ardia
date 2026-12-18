use super::services::{HISTORY_BATCH, saved_origin};
use super::*;
use crate::import_readers::fixture;

fn coordinator(setup: impl FnOnce(&ardia_engine::MockBrowserEngine)) -> Arc<AppCoordinator> {
    coordinator_and_engine(setup).0
}

fn coordinator_and_engine(
    setup: impl FnOnce(&ardia_engine::MockBrowserEngine),
) -> (Arc<AppCoordinator>, Arc<ardia_engine::MockBrowserEngine>) {
    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("cases"),
    ));
    let mock = Arc::new(ardia_engine::MockBrowserEngine::started());
    setup(&mock);
    let engine: Arc<dyn ardia_engine::BrowserEngine> = mock.clone();
    let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    app.start();
    app.pump();
    (app, mock)
}

fn plan_for(source: &str, path: &str, kinds: &[&str]) -> ImportPlan {
    ImportPlan {
        source_id: source.into(),
        source_name: source.into(),
        profiles: vec![ImportBrowserProfile {
            id: "Default".into(),
            name: "Person".into(),
            path: fixture(path).display().to_string(),
            is_default: true,
            ..Default::default()
        }],
        kinds: kinds.iter().map(|k| (*k).to_owned()).collect(),
        ..Default::default()
    }
}

fn chrome(kinds: &[&str]) -> ImportPlan {
    plan_for(
        "chrome",
        "home/Library/Application Support/Google/Chrome/Default",
        kinds,
    )
}

fn begin(app: &AppCoordinator, plan: &ImportPlan) -> u64 {
    app.begin_import(
        &plan.source_name,
        stages_for(&ImportRequest {
            source: plan.source_id.clone(),
            data: plan.kinds.clone(),
        }),
    )
}

fn apply(app: &AppCoordinator, plan: ImportPlan, read: Vec<ReadProfile>) {
    let _serial = crate::telemetry::test_client::serial();
    apply_counted(app, plan, read, None);
}

fn apply_counted(
    app: &AppCoordinator,
    plan: ImportPlan,
    read: Vec<ReadProfile>,
    consent: Option<ardia_telemetry::Consent>,
) {
    let run = begin(app, &plan);
    let cancel = Arc::new(AtomicBool::new(false));
    app.apply_import(run, &cancel, plan, Ok(read), consent);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !app.import_progress().is_some_and(|p| p.finished) {
        assert!(std::time::Instant::now() < deadline, "the import finishes");
        app.pump();
        app.poll_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn settle(app: &AppCoordinator) {
    for _ in 0..80 {
        app.pump();
        app.poll_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn stage(app: &AppCoordinator, key: &str) -> ardia_ui::host_data::ImportStage {
    app.import_progress().unwrap().stage(key).cloned().unwrap()
}

fn history_rows(rows: usize) -> ReadProfile {
    ReadProfile {
        history: Some(Ok((0..rows)
            .map(|n| HistoryEntry {
                url: format!("https://h{n}.example/"),
                title: String::new(),
                visits: 1,
                last_visit_ms: 1.0,
            })
            .collect())),
        ..ReadProfile::default()
    }
}

#[test]
fn a_login_saves_only_under_a_plain_web_origin() {
    let login = |realm: &str| Credential {
        url: "https://form.example/".into(),
        username: "alex".into(),
        password: zeroize::Zeroizing::new("pw".into()),
        realm: Some(realm.into()),
    };
    assert_eq!(saved_origin(&login("https://alex@bank.example/")), None);
    assert_eq!(saved_origin(&login("https://alex:pw@bank.example/")), None);
    assert_eq!(
        saved_origin(&login("https://Bank.Example:443/login")).as_deref(),
        Some("https://bank.example")
    );
    assert_eq!(
        saved_origin(&login("http://a.example:8080/x")).as_deref(),
        Some("http://a.example:8080")
    );
    let android = Credential {
        url: "android://hash@com.example.app/".into(),
        realm: None,
        ..login("unused")
    };
    assert_eq!(
        saved_origin(&android).as_deref(),
        Some("android://hash@com.example.app")
    );
}

#[test]
fn cancelling_stops_the_passwords_still_to_save() {
    use std::sync::atomic::AtomicUsize;
    let cancel = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicUsize::new(0));
    let (stop, counted) = (Arc::clone(&cancel), Arc::clone(&calls));
    let app = coordinator(move |engine| {
        engine.set_service_handler("ac_passwords_add", move |_, _| {
            counted.fetch_add(1, Ordering::SeqCst);
            stop.store(true, Ordering::Release);
            Ok(json!({ "ok": true }))
        });
    });
    let credentials = (0..3)
        .map(|n| Credential {
            url: format!("https://site{n}.example/"),
            username: "alex".into(),
            password: zeroize::Zeroizing::new("pw".into()),
            realm: None,
        })
        .collect();
    let plan = chrome(&["passwords"]);
    let run = begin(&app, &plan);
    app.apply_import(
        run,
        &cancel,
        plan,
        Ok(vec![ReadProfile {
            passwords: Some(Ok(credentials)),
            ..ReadProfile::default()
        }]),
        None,
    );
    settle(&app);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn firefox_passwords_are_saved_under_the_page_that_kept_them() {
    let origins = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let seen = Arc::clone(&origins);
    let app = coordinator(move |engine| {
        engine.set_service_handler("ac_passwords_add", move |_, args| {
            seen.lock()
                .push(args["origin"].as_str().unwrap_or_default().to_owned());
            Ok(json!({ "ok": true }))
        });
    });
    let credential = |url: &str, realm: Option<&str>, password: &str| Credential {
        url: url.into(),
        username: "alex".into(),
        password: zeroize::Zeroizing::new(password.into()),
        realm: realm.map(str::to_owned),
    };
    let read = vec![ReadProfile {
        passwords: Some(Ok(vec![
            credential(
                "https://submit.example/login",
                Some("https://saved.example"),
                "pw",
            ),
            credential("https://basic.example/", Some("Secure Area"), "pw"),
            credential("https://empty.example/", None, ""),
        ])),
        ..ReadProfile::default()
    }];
    apply(&app, chrome(&["passwords"]), read);
    assert_eq!(
        *origins.lock(),
        vec![
            "https://saved.example".to_owned(),
            "https://basic.example".to_owned()
        ]
    );
    assert_eq!(stage(&app, "passwords").done, 2);
}

#[test]
fn a_new_destination_profile_gets_its_history_and_bookmarks() {
    let app = coordinator(|engine| {
        engine.set_service_handler("ac_history_import", |_, _| Ok(json!({ "ok": true })));
        engine.set_service_handler("ac_bookmarks_apply", |_, _| Ok(json!({ "skipped": 0 })));
    });
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("bookmarks.html");
    std::fs::write(
        &file,
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<DL><p><DT><A HREF=\"https://second.example/\">S</A></DL><p>",
    )
    .unwrap();
    let tree = read_source(&ImportSource::BookmarksFile { path: file }).unwrap();
    let mut second = history_rows(2);
    second.name = "Second".into();
    second.bookmarks = Some(Ok(tree));
    apply(
        &app,
        chrome(&["bookmarks", "history"]),
        vec![history_rows(1), second],
    );
    let history = stage(&app, "history");
    assert_eq!((history.done, history.state), (3, StageState::Done));
    assert_eq!(stage(&app, "bookmarks").done, 1);
    settle(&app);
    let state = app.store().snapshot();
    let made = state
        .profile_order
        .iter()
        .find(|id| {
            state
                .profile(id.as_str())
                .is_some_and(|p| p.name == "Second")
        })
        .cloned()
        .expect("the second profile was made");
    let tree = state
        .bookmarks
        .get(&state.engine_profile(&made))
        .expect("its bookmarks");
    assert!(tree.find_url("https://second.example/").is_some());
}

#[test]
fn cancelling_stops_the_history_batches_still_to_send() {
    use std::sync::atomic::AtomicUsize;
    let cancel = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicUsize::new(0));
    let (stop, counted) = (Arc::clone(&cancel), Arc::clone(&calls));
    let app = coordinator(move |engine| {
        engine.set_service_handler("ac_history_import", move |_, _| {
            counted.fetch_add(1, Ordering::SeqCst);
            stop.store(true, Ordering::Release);
            Ok(json!({ "ok": true }))
        });
    });
    let plan = chrome(&["history"]);
    let run = begin(&app, &plan);
    app.apply_import(
        run,
        &cancel,
        plan,
        Ok(vec![history_rows(HISTORY_BATCH * 3)]),
        None,
    );
    settle(&app);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn history_counts_only_rows_the_engine_keeps_and_a_failed_batch_shows() {
    use std::sync::atomic::AtomicUsize;
    let app = coordinator(|engine| {
        engine.set_service_handler("ac_history_import", |_, _| Ok(json!({ "ok": true })));
    });
    let mut read = history_rows(2);
    if let Some(Ok(rows)) = read.history.as_mut() {
        rows.push(HistoryEntry {
            url: "file:///Users/x/notes.txt".into(),
            title: String::new(),
            visits: 1,
            last_visit_ms: 1.0,
        });
        rows.push(HistoryEntry {
            url: "https://never.example/".into(),
            title: String::new(),
            visits: 1,
            last_visit_ms: 0.0,
        });
    }
    apply(&app, chrome(&["history"]), vec![read]);
    assert_eq!(stage(&app, "history").done, 2);

    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let app = coordinator(move |engine| {
        engine.set_service_handler("ac_history_import", move |_, _| {
            if counted.fetch_add(1, Ordering::SeqCst) == 1 {
                Err(ardia_engine::EngineError::Failed("disk full".into()))
            } else {
                Ok(json!({ "ok": true }))
            }
        });
    });
    apply(
        &app,
        chrome(&["history"]),
        vec![history_rows(HISTORY_BATCH + 1)],
    );
    let history = stage(&app, "history");
    assert_eq!(history.done, HISTORY_BATCH);
    assert!(matches!(history.state, StageState::Failed(_)));
}

#[test]
fn history_counts_each_new_page_once_and_skips_pages_already_in_history() {
    let app = coordinator(|engine| {
        engine.set_service_handler("ac_history_import", |_, _| Ok(json!({ "ok": true })));
    });
    let target = app.store().snapshot().last_active_profile();
    let _ = app.dispatch_quietly(ardia_state::Action::ReplaceHistory {
        profile: target,
        entries: vec![ardia_state::history::HistoryEntry {
            url: "https://h0.example/".into(),
            title: String::new(),
            favicon: None,
            visits: 1,
            last_visit: 1,
            visit_times: Vec::new(),
        }],
    });
    let mut read = history_rows(3);
    if let Some(Ok(rows)) = read.history.as_mut() {
        let again = rows[1].clone();
        rows.push(again);
    }
    apply(&app, chrome(&["history"]), vec![read]);
    assert_eq!(stage(&app, "history").done, 2);
}

#[test]
fn a_split_keeps_every_pane_when_one_page_is_already_pinned() {
    let app = coordinator(|_| {});
    let profile = app.store().snapshot().last_active_profile();
    let pinned = IncomingTab {
        url: "https://mail.example/".into(),
        title: "Mail".into(),
        custom_title: None,
        pin: Some(ardia_state::model::TabPin::Row),
        split_id: None,
    };
    assert_eq!(
        app.import_tab_list(&profile, &[pinned], None, false).len(),
        1
    );
    let link = |url: &str| PinNode {
        title: url.into(),
        url: Some(url.into()),
        ..PinNode::default()
    };
    let space = SpaceSuggestion {
        id: "s".into(),
        name: "S".into(),
        pinned: vec![PinNode {
            role: Some(crate::import_readers::SPLIT_ROLE.into()),
            children: vec![
                link("https://docs.example/a"),
                link("https://mail.example/"),
            ],
            ..PinNode::default()
        }],
        ..SpaceSuggestion::default()
    };
    app.import_space(&profile, &space);
    let state = app.store().snapshot();
    let split_urls: Vec<Vec<String>> = state
        .splits
        .values()
        .map(|split| {
            split
                .tab_ids()
                .iter()
                .filter_map(|id| state.tab(id.as_str()).map(|t| t.url.clone()))
                .collect()
        })
        .collect();
    assert!(
        split_urls.contains(&vec![
            "https://docs.example/a".to_owned(),
            "https://mail.example/".to_owned()
        ]),
        "{split_urls:?}"
    );
    app.import_space(&profile, &space);
    assert_eq!(app.store().snapshot().splits.len(), split_urls.len());
}

#[test]
fn a_deselected_dia_profile_is_never_taken_for_a_folderless_one() {
    use crate::import_readers::dia_tabs;
    let windows: Vec<dia_tabs::ScriptWindow> =
        serde_json::from_slice(&std::fs::read(fixture("dia/applescript-windows.json")).unwrap())
            .unwrap();
    let result = dia_tabs::build(&windows);
    let mut plan = plan_for(
        "dia",
        "home/Library/Application Support/Dia/User Data/Profile 2",
        &["tabs", "pinnedTabs"],
    );
    plan.profiles[0].id = "Profile 2".into();
    plan.profiles[0].name = "Work".into();
    let read = read_plan_reading(&plan, None, &AtomicBool::new(false), None, true, &|| {
        Some(Ok(result.clone()))
    })
    .unwrap();
    assert_eq!(
        read.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        vec!["Work"]
    );
}

#[test]
fn a_deselected_dia_profile_stays_out_when_a_chosen_one_has_vanished() {
    use crate::import_readers::dia_tabs;
    let windows: Vec<dia_tabs::ScriptWindow> =
        serde_json::from_slice(&std::fs::read(fixture("dia/applescript-windows.json")).unwrap())
            .unwrap();
    let result = dia_tabs::build(&windows);
    let mut plan = plan_for(
        "dia",
        "home/Library/Application Support/Dia/User Data/Profile 2",
        &["tabs", "pinnedTabs"],
    );
    plan.profiles[0].id = "Profile 2".into();
    plan.profiles[0].name = "Work".into();
    let mut gone = plan.profiles[0].clone();
    gone.id = "Profile 9".into();
    gone.name = "Gone".into();
    gone.path = fixture("home/Library/Application Support/Dia/User Data/Profile 9")
        .display()
        .to_string();
    gone.is_default = false;
    plan.profiles.push(gone);
    let read = read_plan_reading(&plan, None, &AtomicBool::new(false), None, true, &|| {
        Some(Ok(result.clone()))
    })
    .unwrap();
    assert!(
        read.iter().all(|r| r.name != "Personal"),
        "{:?}",
        read.iter().map(|r| r.name.as_str()).collect::<Vec<_>>()
    );
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;

    #[test]
    fn firefox_notes_the_container_and_private_cookies_it_left_behind() {
        let plan = plan_for(
            "firefox",
            "home/Library/Application Support/Firefox/Profiles/abcd1234.default-release",
            &["cookies"],
        );
        let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
        assert!(
            read[0].notes.contains(
                &"3 cookies from containers or private windows weren't imported.".to_owned()
            ),
            "{:?}",
            read[0].notes
        );
    }

    fn zen_main(kinds: &[&str]) -> ImportPlan {
        let root = fixture("home/Library/Application Support/zen");
        let zen = crate::import::definition("zen").unwrap();
        let main = crate::import::firefox_profiles(zen, &root)
            .into_iter()
            .find(|p| p.is_default)
            .unwrap();
        ImportPlan {
            source_id: "zen".into(),
            source_name: "Zen".into(),
            profiles: vec![main],
            kinds: kinds.iter().map(|k| (*k).to_owned()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn zen_with_every_space_unchecked_imports_no_space() {
        let mut plan = zen_main(&["tabs", "spaces", "pinnedTabs"]);
        plan.spaces_chosen = true;
        let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
        assert!(
            read[0]
                .spaces
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn zen_essentials_alone_still_come_over() {
        let plan = zen_main(&["favorites"]);
        let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
        let app = coordinator(|_| {});
        let before = app.store().snapshot().profile_order.len();
        apply(&app, plan, read);
        let favorites = stage(&app, "favorites");
        assert!(favorites.done > 0, "{favorites:?}");
        assert_eq!(app.store().snapshot().profile_order.len(), before);
    }

    #[test]
    fn undecryptable_secrets_fail_the_kind_or_leave_a_note() {
        use crate::import_readers::chromium_secrets::Outcome;
        let mut read = ReadProfile::default();
        let none: Outcome<u8> = Outcome {
            items: Vec::new(),
            undecryptable: 3,
        };
        assert!(read::chromium::decrypted(none, "password", "Chrome", &mut read).is_err());
        let some = Outcome {
            items: vec![1u8],
            undecryptable: 1,
        };
        assert_eq!(
            read::chromium::decrypted(some, "cookie", "Chrome", &mut read).unwrap(),
            vec![1]
        );
        assert_eq!(
            read.notes,
            vec!["1 cookie couldn't be decrypted.".to_owned()]
        );
        assert_eq!(read.secrets_left, 2);

        let secrets: Value =
            serde_json::from_slice(&std::fs::read(fixture("secrets.json")).unwrap()).unwrap();
        let key = crate::import_readers::chromium_secrets::derive_key(
            secrets["chromiumSafeStorageSecret"]
                .as_str()
                .unwrap()
                .as_bytes(),
        );
        let read = read_plan_with(
            &chrome(&["passwords"]),
            None,
            &AtomicBool::new(false),
            Some(key),
        )
        .unwrap();
        assert!(
            read[0]
                .notes
                .contains(&"1 password couldn't be decrypted.".to_owned()),
            "{:?}",
            read[0].notes
        );
    }

    #[test]
    fn chrome_addresses_come_over_without_the_key_and_cards_with_it() {
        let landed = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let seen = Arc::clone(&landed);
        let app = coordinator(move |engine| {
            engine.set_service_handler("ac_autofill_import", move |_, args| {
                let count = |key: &str| args[key].as_array().map_or(0, Vec::len);
                seen.lock().push((count("addresses"), count("cards")));
                Ok(json!({ "addresses": count("addresses"), "cards": count("cards") }))
            });
        });
        let mut plan = chrome(&["autofill"]);
        plan.without_key = true;
        assert!(!needs_unlock(&plan));
        assert!(needs_unlock(&chrome(&["autofill"])));
        let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
        assert!(
            read[0].notes.iter().any(|n| n.contains("3 saved cards")),
            "{:?}",
            read[0].notes
        );
        apply(&app, plan, read);
        assert_eq!(*landed.lock(), vec![(3, 0)]);
        let progress = app.import_progress().unwrap();
        assert_eq!(progress.addresses, 3);
        assert_eq!(progress.stage("autofill").unwrap().done, 3);
    }

    #[test]
    fn arc_on_duckduckgo_makes_it_the_search_engine_unless_one_was_chosen() {
        use ardia_ui::host_data::EngineChoice;
        let arc = || {
            plan_for(
                "arc",
                "home/Library/Application Support/Arc/User Data/Default",
                &["extensions"],
            )
        };
        let read = || {
            read_plan_reading(&arc(), None, &AtomicBool::new(false), None, false, &|| None).unwrap()
        };
        assert_eq!(
            read()[0].search_engine.as_ref().map(|e| e.name.as_str()),
            Some("DuckDuckGo")
        );
        let app = coordinator(|_| {});
        apply(&app, arc(), read());
        assert_eq!(app.store().snapshot().settings.search_engine, "duckduckgo");
        let notice = app.import_progress().unwrap().search_engine.unwrap();
        assert!(!notice.offered);
        assert_eq!(notice.name, "DuckDuckGo");

        let app = coordinator(|_| {});
        app.dispatch_quietly(ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("searchEngine", "kagi"),
            from_sync: false,
        });
        apply(&app, arc(), read());
        assert_eq!(app.store().snapshot().settings.search_engine, "kagi");
        let notice = app.import_progress().unwrap().search_engine.unwrap();
        assert!(notice.offered);
        assert_eq!(notice.choice, EngineChoice::Known("duckduckgo".into()));
    }

    #[test]
    fn cookies_count_what_the_engine_imported() {
        let _client = crate::telemetry::test_client::start(true);
        let on = ardia_telemetry::consent_now();
        ardia_telemetry::counts::take(on.as_ref());
        let app = coordinator(|engine| {
            engine.set_service_handler("ac_cookies_import", |_, args| {
                let sent = args["cookies"].as_array().map_or(0, Vec::len);
                Ok(json!({ "imported": sent - 1, "rejected": 1, "existing": 0 }))
            });
        });
        let cookie = |name: &str| crate::import_readers::chromium_secrets::Cookie {
            domain: ".example.com".into(),
            name: name.into(),
            value: zeroize::Zeroizing::new("v".into()),
            path: "/".into(),
            created: None,
            expires: None,
            last_access: None,
            secure: true,
            http_only: false,
            same_site: "lax",
            priority: "medium",
            source_scheme: "secure",
            source_port: 443,
            partition: None,
        };
        let read = vec![ReadProfile {
            cookies: Some(Ok(vec![cookie("a"), cookie("b"), cookie("c")])),
            ..ReadProfile::default()
        }];
        apply_counted(&app, chrome(&["cookies"]), read, on.clone());
        assert_eq!(stage(&app, "cookies").done, 2);
        let taken = ardia_telemetry::counts::take(on.as_ref());
        assert_eq!(taken.get("import_cookies_rejected"), Some(&json!(1)));
    }

    #[test]
    fn decrypted_cookies_reach_the_engine_only_through_a_secret_call() {
        let (app, mock) = coordinator_and_engine(|engine| {
            engine.set_service_handler("ac_cookies_import", |_, args| {
                let sent = args["cookies"].as_array().map_or(0, Vec::len);
                Ok(json!({ "imported": sent }))
            });
        });
        let read = vec![ReadProfile {
            cookies: Some(Ok(vec![crate::import_readers::chromium_secrets::Cookie {
                domain: ".example.com".into(),
                name: "session".into(),
                value: zeroize::Zeroizing::new("cookie-secret-value".into()),
                path: "/".into(),
                created: None,
                expires: None,
                last_access: None,
                secure: true,
                http_only: true,
                same_site: "lax",
                priority: "medium",
                source_scheme: "secure",
                source_port: 443,
                partition: None,
            }])),
            ..ReadProfile::default()
        }];
        apply(&app, chrome(&["cookies"]), read);
        assert_eq!(stage(&app, "cookies").done, 1);
        let sent: Vec<Value> = mock
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                ardia_engine::mock::MockCall::Service { name, args, .. }
                    if name == "ac_cookies_import" =>
                {
                    Some(args)
                }
                _ => None,
            })
            .collect();
        assert_eq!(sent, vec![json!("<secret>")]);
    }
}

fn engine_read(engine: ImportedSearchEngine) -> Vec<ReadProfile> {
    vec![ReadProfile {
        default_profile: true,
        search_engine: Some(engine),
        ..ReadProfile::default()
    }]
}

fn duckduckgo() -> ImportedSearchEngine {
    ImportedSearchEngine {
        name: "DuckDuckGo".into(),
        keyword: "duckduckgo.com".into(),
        url: "https://duckduckgo.com/?q={searchTerms}".into(),
        prepopulate_id: Some(92),
    }
}

fn choose_engine(app: &AppCoordinator, id: &str) {
    app.dispatch_quietly(ardia_state::Action::UpdateSettings {
        patch: ardia_state::settings::SettingsPatch::new().set("searchEngine", id),
        from_sync: false,
    });
}

#[test]
fn a_cancelled_import_leaves_the_search_engine_alone() {
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = Arc::clone(&cancel);
    let app = coordinator(move |engine| {
        engine.set_service_handler("ac_history_import", move |_, _| {
            stop.store(true, Ordering::Release);
            Ok(json!({ "ok": true }))
        });
    });
    let before = app.store().snapshot().settings.search_engine.clone();
    let mut read = engine_read(duckduckgo());
    read[0].history = history_rows(1).history;
    let plan = chrome(&["history"]);
    let run = begin(&app, &plan);
    app.apply_import(run, &cancel, plan, Ok(read), None);
    settle(&app);
    assert_ne!(before, "duckduckgo");
    assert_eq!(app.store().snapshot().settings.search_engine, before);
}

#[test]
fn first_setup_brings_the_search_engine_over_even_after_a_choice() {
    let app = coordinator(|_| {});
    choose_engine(&app, "kagi");
    let mut plan = chrome(&["extensions"]);
    plan.first_setup = true;
    apply(&app, plan, engine_read(duckduckgo()));
    assert_eq!(app.store().snapshot().settings.search_engine, "duckduckgo");
    assert!(
        !app.import_progress()
            .unwrap()
            .search_engine
            .unwrap()
            .offered
    );
}

#[test]
fn first_setup_switches_to_an_engine_whose_shortcut_a_site_search_uses() {
    let app = coordinator(|_| {});
    let settings = app.store().snapshot().settings.clone();
    let patch = ardia_ui::settings::subpages::site_search_patch_for(
        &settings,
        None,
        "Foo",
        "www.foo.example",
        "https://www.foo.example/search?q=%s",
        "",
    )
    .unwrap();
    app.dispatch_quietly(ardia_state::Action::UpdateSettings {
        patch,
        from_sync: false,
    });
    let foo = ImportedSearchEngine {
        name: "Foo".into(),
        keyword: "foo.example".into(),
        url: "https://foo.example/?q={searchTerms}".into(),
        prepopulate_id: None,
    };
    let mut plan = chrome(&["extensions"]);
    plan.first_setup = true;
    apply(&app, plan, engine_read(foo));
    let settings = app.store().snapshot().settings.clone();
    let chosen = settings
        .custom_search_engines
        .iter()
        .find(|e| e.id == settings.search_engine)
        .unwrap();
    assert_eq!(chosen.keyword, "foo.example-2");
    assert_eq!(chosen.url, "https://foo.example/?q=%s");
}

#[test]
fn an_imported_engine_with_an_occupied_keyword_and_host_still_gets_an_offer() {
    let app = coordinator(|_| {});
    let patch = ardia_ui::settings::subpages::engine_patch_for(
        &app.store().snapshot().settings,
        None,
        "Original",
        "foo.example",
        "https://foo.example/old?q=%s",
    )
    .unwrap();
    app.dispatch_quietly(ardia_state::Action::UpdateSettings {
        patch,
        from_sync: false,
    });
    choose_engine(&app, "kagi");
    let imported = ImportedSearchEngine {
        name: "New".into(),
        keyword: "foo.example".into(),
        url: "https://foo.example/new?q={searchTerms}".into(),
        prepopulate_id: None,
    };
    apply(&app, chrome(&["extensions"]), engine_read(imported));
    let notice = app.import_progress().unwrap().search_engine.unwrap();
    assert!(notice.offered);
    let settings = app.store().snapshot().settings.clone();
    assert_eq!(settings.search_engine, "kagi");
    let offer = ardia_ui::import::offered_engine(&settings, &notice.choice).unwrap();
    assert!(offer.renamed);
    let patch = offer.added.unwrap();
    assert_eq!(
        patch.get("customSearchEngines").unwrap()[1]["keyword"],
        "foo.example-2"
    );
}

#[test]
fn an_offer_for_your_own_engine_keeps_its_address_in_case_it_is_deleted() {
    use ardia_ui::host_data::EngineChoice;
    let app = coordinator(|_| {});
    let settings = app.store().snapshot().settings.clone();
    let patch = ardia_ui::settings::subpages::engine_patch_for(
        &settings,
        None,
        "Mine",
        "mine",
        "https://search.mine.example/?q=%s",
    )
    .unwrap();
    app.dispatch_quietly(ardia_state::Action::UpdateSettings {
        patch,
        from_sync: false,
    });
    choose_engine(&app, "kagi");
    let mine = ImportedSearchEngine {
        name: "Mine".into(),
        keyword: "mine".into(),
        url: "https://search.mine.example/?q={searchTerms}".into(),
        prepopulate_id: None,
    };
    apply(&app, chrome(&["extensions"]), engine_read(mine));
    let notice = app.import_progress().unwrap().search_engine.unwrap();
    assert!(notice.offered);
    assert_eq!(
        notice.choice,
        EngineChoice::Custom {
            name: "Mine".into(),
            keyword: "mine".into(),
            url: "https://search.mine.example/?q=%s".into(),
        }
    );
}

#[test]
fn reimporting_arcs_archive_with_fractional_times_adds_nothing_new() {
    use crate::import_readers::arc_extras::{Archive, ArchivedTab};
    let app = coordinator(|_| {});
    let archive = Archive {
        tabs: vec![ArchivedTab {
            url: "https://archived.example/".into(),
            title: "Old".into(),
            custom_title: None,
            archived_at: ardia_state::store::now_ms() as f64 - 1000.75,
            space_id: None,
            space_name: None,
            auto: true,
        }],
        ..Archive::default()
    };
    let target = app.store().snapshot().last_active_profile();
    let named = |_: &str| None;
    let spaces = std::collections::HashMap::new();
    let homes = crate::import_apply::ArcHomes {
        spaces: &spaces,
        named: &named,
        fallback: target,
    };
    assert_eq!(app.import_arc_archive(&archive, &homes).tabs, 1);
    let again = app.import_arc_archive(&archive, &homes);
    assert_eq!((again.tabs, again.already), (0, 1));
    assert_eq!(app.store().snapshot().closed.cleaned_tabs.len(), 1);
}

#[test]
fn extension_profile_pages_count_each_open_and_the_ones_sent_to_another_window() {
    let app = coordinator(|_| {});
    let _client = crate::telemetry::test_client::start(true);
    let on = ardia_telemetry::consent_now();
    let default = app.store().snapshot().last_active_profile();
    let work = app
        .dispatch_action(ardia_state::Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .expect("a profile")
        .profile
        .expect("a profile id");
    let work_window = app
        .dispatch_action(ardia_state::Action::OpenWindow {
            kind: ardia_state::windows::WindowKind::Main,
            profile: Some(work.clone()),
            url: None,
            frame: None,
        })
        .expect("a window")
        .window
        .expect("a window id");
    app.pump();
    assert_eq!(
        app.store().snapshot().focus_order.first(),
        Some(&work_window)
    );
    let _ = ardia_telemetry::counts::take(on.as_ref());
    let field = |fields: &serde_json::Map<String, Value>, name: &str| {
        fields.get(name).and_then(Value::as_u64).unwrap_or(0)
    };
    let store = ["https://chromewebstore.google.com/detail/abc".to_owned()];
    app.open_in_extension_profile(&work, &store);
    let fields = ardia_telemetry::counts::take(on.as_ref());
    assert_eq!(field(&fields, "extension_profile_page_opens"), 1);
    assert_eq!(field(&fields, "extension_profile_page_reroutes"), 0);
    app.open_in_extension_profile(&default, &store);
    let fields = ardia_telemetry::counts::take(on.as_ref());
    assert_eq!(field(&fields, "extension_profile_page_opens"), 1);
    assert_eq!(field(&fields, "extension_profile_page_reroutes"), 1);
    app.open_store_pages(&default, &store);
    let fields = ardia_telemetry::counts::take(on.as_ref());
    assert_eq!(field(&fields, "extension_profile_page_opens"), 0);
}

#[test]
fn arc_full_multi_space_import_reuses_single_main_window_and_skips_private_or_small_windows() {
    let app = coordinator(|engine| {
        engine.set_service_handler("ac_history_import", |_, _| Ok(json!({ "ok": true })));
        engine.set_service_handler("ac_bookmarks_apply", |_, _| Ok(json!({ "skipped": 0 })));
    });
    let main_window = app.store().snapshot().window_order[0].clone();
    let _incognito = app
        .dispatch_action(ardia_state::Action::OpenWindow {
            kind: ardia_state::windows::WindowKind::Incognito,
            profile: None,
            url: None,
            frame: None,
        })
        .expect("incognito window")
        .window
        .expect("incognito id");
    let _little = app
        .dispatch_action(ardia_state::Action::OpenWindow {
            kind: ardia_state::windows::WindowKind::LittleArdia,
            profile: None,
            url: None,
            frame: None,
        })
        .expect("little window")
        .window
        .expect("little id");
    app.pump();
    let windows_before = app.store().snapshot().window_order.len();
    let make_space = |i: usize, profile_id: &str| SpaceSuggestion {
        id: format!("S-{i}"),
        name: format!("Space {i}"),
        profile_id: profile_id.into(),
        pinned: vec![
            PinNode {
                title: format!("Pin {i}"),
                url: Some(format!("https://pin-{i}.example/")),
                ..PinNode::default()
            },
            PinNode {
                title: format!("Folder {i}"),
                children: vec![PinNode {
                    title: format!("Nested {i}"),
                    url: Some(format!("https://nested-{i}.example/")),
                    ..PinNode::default()
                }],
                ..PinNode::default()
            },
        ],
        tabs: vec![ImportedTab {
            url: format!("https://today-{i}.example/"),
            title: format!("Today {i}"),
            ..ImportedTab::default()
        }],
        ..SpaceSuggestion::default()
    };
    let read = vec![
        ReadProfile {
            name: "Default".into(),
            spaces: Some(Ok(vec![
                make_space(0, "Default"),
                make_space(1, "Default"),
                make_space(2, "Default"),
            ])),
            favorites: Some(Ok(vec![ImportedTab {
                url: "https://fav-default.example/".into(),
                title: "Fav".into(),
                pinned: true,
                ..ImportedTab::default()
            }])),
            history: Some(Ok(vec![
                HistoryEntry {
                    url: "https://h1.example/".into(),
                    title: "H1".into(),
                    visits: 1,
                    last_visit_ms: 1_700_000_000_000.0,
                },
                HistoryEntry {
                    url: "https://inf.example/".into(),
                    title: "Inf".into(),
                    visits: 1,
                    last_visit_ms: f64::INFINITY,
                },
            ])),
            ..ReadProfile::default()
        },
        ReadProfile {
            name: "Work Profile".into(),
            spaces: Some(Ok(vec![
                make_space(3, "Profile 1"),
                make_space(4, "Profile 1"),
                make_space(5, "Profile 1"),
            ])),
            favorites: Some(Ok(vec![ImportedTab {
                url: "https://fav-work.example/".into(),
                title: "Fav Work".into(),
                pinned: true,
                ..ImportedTab::default()
            }])),
            ..ReadProfile::default()
        },
    ];
    let plan = ImportPlan {
        source_id: "arc".into(),
        source_name: "Arc".into(),
        kinds: vec![
            "tabs".into(),
            "spaces".into(),
            "pinnedTabs".into(),
            "favorites".into(),
            "history".into(),
        ],
        ..Default::default()
    };
    apply(&app, plan, read);
    let state = app.store().snapshot();
    assert_eq!(state.window_order.len(), windows_before);
    assert_eq!(state.profile_order.len(), 6);
    assert_eq!(stage(&app, "history").done, 1);
    let imported_tabs: Vec<_> = state
        .tabs
        .values()
        .filter(|t| t.url.ends_with(".example/"))
        .collect();
    assert_eq!(imported_tabs.len(), 20);
    assert!(
        imported_tabs
            .iter()
            .all(|t| t.window_id == main_window && !t.profile_id.is_incognito())
    );
}

#[test]
fn open_folder_tree_dedupes_against_open_tabs_instead_of_pinned_tabs() {
    let app = coordinator(|_| {});
    let profile = app.store().snapshot().last_active_profile();
    let pinned = IncomingTab {
        url: "https://shared.example/".into(),
        title: "Shared".into(),
        custom_title: None,
        pin: Some(ardia_state::model::TabPin::Row),
        split_id: None,
    };
    assert_eq!(
        app.import_tab_list(&profile, &[pinned], None, false).len(),
        1
    );
    let open = IncomingTab {
        url: "https://open.example/".into(),
        title: "Open".into(),
        custom_title: None,
        pin: None,
        split_id: None,
    };
    assert_eq!(app.import_tab_list(&profile, &[open], None, false).len(), 1);
    let folder = PinNode {
        title: "Open Group".into(),
        children: vec![
            PinNode {
                title: "Shared".into(),
                url: Some("https://shared.example/".into()),
                ..PinNode::default()
            },
            PinNode {
                title: "Open".into(),
                url: Some("https://open.example/".into()),
                ..PinNode::default()
            },
        ],
        ..PinNode::default()
    };
    let mut skipped = 0;
    let (tabs, groups) = app.import_folder_tree(&profile, &folder, false, &mut skipped);
    assert_eq!((tabs, groups, skipped), (1, 1, 0));
    let state = app.store().snapshot();
    let group = state
        .groups
        .values()
        .find(|g| g.name == "Open Group")
        .expect("open group created");
    assert!(!group.pinned);
    assert_eq!(group.tab_ids.len(), 1);
    assert_eq!(
        state.tab(group.tab_ids[0].as_str()).unwrap().url,
        "https://shared.example/"
    );
}

#[test]
fn store_pages_open_in_requested_profile_within_single_main_window() {
    let app = coordinator(|_| {});
    let work = app
        .dispatch_action(ardia_state::Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .expect("work profile")
        .profile
        .expect("work id");
    let url =
        "https://chromewebstore.google.com/detail/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned();
    app.open_store_pages(&work, std::slice::from_ref(&url));
    let state = app.store().snapshot();
    assert_eq!(state.window_order.len(), 1);
    let opened = state
        .tabs
        .values()
        .find(|t| t.url == url)
        .expect("store page opened");
    assert_eq!(opened.profile_id, work);
}

#[test]
fn pinned_folder_dedupes_same_url_across_nested_folders() {
    let app = coordinator(|_| {});
    let profile = app.store().snapshot().last_active_profile();
    let folder = PinNode {
        title: "Outer".into(),
        children: vec![
            PinNode {
                title: "Same".into(),
                url: Some("https://dup.example/".into()),
                ..PinNode::default()
            },
            PinNode {
                title: "Inner".into(),
                children: vec![
                    PinNode {
                        title: "Same Again".into(),
                        url: Some("https://dup.example#".into()),
                        ..PinNode::default()
                    },
                    PinNode {
                        title: "Unique".into(),
                        url: Some("https://unique.example/".into()),
                        ..PinNode::default()
                    },
                ],
                ..PinNode::default()
            },
        ],
        ..PinNode::default()
    };
    let mut skipped = 0;
    let (tabs, groups) = app.import_folder_tree(&profile, &folder, true, &mut skipped);
    assert_eq!((tabs, groups, skipped), (2, 2, 0));
    let state = app.store().snapshot();
    assert_eq!(
        state
            .tabs
            .values()
            .filter(|t| t.url.starts_with("https://dup.example/"))
            .count(),
        1
    );
}

#[test]
fn store_pages_open_a_main_window_instead_of_using_little_ardia() {
    let app = coordinator(|_| {});
    let profile = app.store().snapshot().last_active_profile();
    let initial = app.store().snapshot().window_order[0].clone();
    let little = app
        .dispatch_action(ardia_state::Action::OpenWindow {
            kind: ardia_state::windows::WindowKind::LittleArdia,
            profile: None,
            url: None,
            frame: None,
        })
        .expect("little window")
        .window
        .expect("little id");
    let _ = app.dispatch_action(ardia_state::Action::CloseWindow { window: initial });
    app.pump();
    let url =
        "https://chromewebstore.google.com/detail/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_owned();
    app.open_store_pages(&profile, std::slice::from_ref(&url));
    let state = app.store().snapshot();
    let opened = state
        .tabs
        .values()
        .find(|t| t.url == url)
        .expect("store page opened");
    assert_ne!(opened.window_id, little);
    assert_eq!(
        state.window(opened.window_id.as_str()).unwrap().kind,
        ardia_state::windows::WindowKind::Main
    );
}

#[test]
fn import_space_preserves_interleaved_pins_and_folders_across_positions() {
    for (label, position, active_setup) in [
        ("top", "top", "plain"),
        ("next-group", "nextToCurrent", "group"),
        ("next-split", "nextToCurrent", "split"),
        ("bottom", "bottom", "plain"),
    ] {
        let app = coordinator(|_| {});
        let _ = app.dispatch_action(ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new()
                .set("newTabPosition", serde_json::json!(position)),
            from_sync: false,
        });
        let profile = app.store().snapshot().last_active_profile();
        let win = app.store().snapshot().window_order[0].clone();
        let seed_a = app
            .dispatch_action(ardia_state::Action::NewTab {
                window: win.clone(),
                tab: ardia_state::actions::NewTab {
                    url: Some("https://seed-a.example/".into()),
                    profile: Some(profile.clone()),
                    ..Default::default()
                },
            })
            .expect("seed a")
            .tab
            .expect("seed a id");
        let seed_b = app
            .dispatch_action(ardia_state::Action::NewTab {
                window: win.clone(),
                tab: ardia_state::actions::NewTab {
                    url: Some("https://seed-b.example/".into()),
                    profile: Some(profile.clone()),
                    ..Default::default()
                },
            })
            .expect("seed b")
            .tab
            .expect("seed b id");
        match active_setup {
            "group" => {
                let _ = app.dispatch_action(ardia_state::Action::GroupTabs {
                    tabs: vec![seed_a.clone(), seed_b],
                    name: "Existing".into(),
                    pinned: false,
                });
                let _ = app.dispatch_action(ardia_state::Action::ActivateTab { tab: seed_a });
            }
            "split" => {
                let _ = app.dispatch_action(ardia_state::Action::SplitTabs {
                    tabs: vec![seed_a.clone(), seed_b],
                    orientation: ardia_state::model::Orientation::Horizontal,
                });
                let _ = app.dispatch_action(ardia_state::Action::ActivateTab { tab: seed_a });
            }
            _ => {}
        }

        let pin_link = |title: &str, url: &str| crate::import_readers::PinNode {
            title: title.into(),
            url: Some(url.into()),
            ..Default::default()
        };
        let open_tab = |title: &str, url: &str| crate::import_readers::ImportedTab {
            title: title.into(),
            url: url.into(),
            ..Default::default()
        };
        let space = crate::import_readers::SpaceSuggestion {
            id: "sp-1".into(),
            name: "Main".into(),
            favorites: vec![
                open_tab("Fav 1", "https://fav1.example/"),
                open_tab("Fav 2", "https://fav2.example/"),
            ],
            pinned: vec![
                crate::import_readers::PinNode {
                    title: "Folder 1".into(),
                    children: vec![
                        pin_link("A1", "https://a1.example/"),
                        pin_link("A2", "https://a2.example/"),
                        pin_link("A3", "https://a3.example/"),
                    ],
                    ..Default::default()
                },
                pin_link("Row 1", "https://row1.example/"),
                crate::import_readers::PinNode {
                    title: "Folder 2".into(),
                    children: vec![
                        pin_link("B1", "https://b1.example/"),
                        crate::import_readers::PinNode {
                            title: "Sub".into(),
                            children: vec![
                                pin_link("S1", "https://s1.example/"),
                                pin_link("S2", "https://s2.example/"),
                            ],
                            ..Default::default()
                        },
                        pin_link("B2", "https://b2.example/"),
                    ],
                    ..Default::default()
                },
                pin_link("Row 2", "https://row2.example/"),
            ],
            open_groups: vec![
                crate::import_readers::PinNode {
                    title: "Open 1".into(),
                    children: vec![
                        pin_link("OG1A", "https://og1a.example/"),
                        pin_link("OG1B", "https://og1b.example/"),
                    ],
                    ..Default::default()
                },
                crate::import_readers::PinNode {
                    title: "Open 2".into(),
                    children: vec![
                        pin_link("OG2A", "https://og2a.example/"),
                        pin_link("OG2B", "https://og2b.example/"),
                    ],
                    ..Default::default()
                },
            ],
            tabs: vec![
                open_tab("Open A", "https://open-a.example/"),
                open_tab("Open B", "https://open-b.example/"),
                open_tab("Open C", "https://open-c.example/"),
            ],
            ..Default::default()
        };

        let (count, skipped) = app.import_space(&profile, &space);
        assert_eq!((count, skipped), (18, 0), "case={label}");

        let state = app.store().snapshot();
        let w = &state.windows[&win];
        let imported_urls: Vec<&str> = w
            .tab_ids
            .iter()
            .filter_map(|id| state.tabs.get(id))
            .filter(|t| {
                t.profile_id == profile && !t.url.is_empty() && !t.url.starts_with("https://seed-")
            })
            .map(|t| t.url.as_str())
            .collect();
        assert_eq!(
            imported_urls,
            vec![
                "https://fav1.example/",
                "https://fav2.example/",
                "https://a1.example/",
                "https://a2.example/",
                "https://a3.example/",
                "https://row1.example/",
                "https://b1.example/",
                "https://s1.example/",
                "https://s2.example/",
                "https://b2.example/",
                "https://row2.example/",
                "https://og1a.example/",
                "https://og1b.example/",
                "https://og2a.example/",
                "https://og2b.example/",
                "https://open-a.example/",
                "https://open-b.example/",
                "https://open-c.example/",
            ],
            "interleaved pins, folders, and open tabs must keep exact order for case={label}"
        );
    }
}

#[test]
fn open_store_pages_preserves_order_with_new_tab_position_top() {
    let app = coordinator(|_| {});
    let _ = app.dispatch_action(ardia_state::Action::UpdateSettings {
        patch: ardia_state::settings::SettingsPatch::new()
            .set("newTabPosition", serde_json::json!("top")),
        from_sync: false,
    });
    let profile = app.store().snapshot().last_active_profile();
    let urls = vec![
        "https://store-a.example/".to_owned(),
        "https://store-b.example/".to_owned(),
        "https://store-c.example/".to_owned(),
    ];
    app.open_store_pages(&profile, &urls);
    let state = app.store().snapshot();
    let win = &state.windows[&state.window_order[0]];
    let opened: Vec<&str> = win
        .tab_ids
        .iter()
        .filter_map(|id| state.tabs.get(id))
        .filter(|t| !t.url.is_empty())
        .map(|t| t.url.as_str())
        .collect();
    assert_eq!(
        opened,
        vec![
            "https://store-a.example/",
            "https://store-b.example/",
            "https://store-c.example/",
        ]
    );
}

fn open_tab(url: &str) -> IncomingTab {
    IncomingTab {
        url: url.into(),
        title: url.into(),
        custom_title: None,
        pin: None,
        split_id: None,
    }
}

fn link(url: &str) -> PinNode {
    PinNode {
        title: url.into(),
        url: Some(url.into()),
        ..PinNode::default()
    }
}

fn imported_urls(app: &AppCoordinator, ids: &[ardia_state::TabId]) -> Vec<String> {
    let state = app.store().snapshot();
    ids.iter().map(|id| state.tabs[id].url.clone()).collect()
}

#[test]
fn a_tab_batch_keeps_every_screen_of_a_web_app_and_skips_true_duplicates() {
    let app = coordinator(|_| {});
    let profile = app.store().snapshot().last_active_profile();
    let first = app.import_tab_list(
        &profile,
        &[open_tab("https://mail.example/mail/u/0/#inbox")],
        None,
        false,
    );
    assert_eq!(first.len(), 1);
    let batch = [
        "https://mail.example/mail/u/0/#inbox",
        "https://mail.example/mail/u/0/#spam",
        "https://mail.example/mail/u/0#spam",
        "https://search.example/find?q=/",
        "https://search.example/find?q=",
        "https://docs.example/page/",
        "https://docs.example/page#",
    ]
    .map(open_tab);
    let made = app.import_tab_list(&profile, &batch, None, false);
    assert_eq!(
        imported_urls(&app, &made),
        [
            "https://mail.example/mail/u/0/#spam",
            "https://search.example/find?q=/",
            "https://search.example/find?q=",
            "https://docs.example/page/",
        ]
    );
}

#[test]
fn a_pinned_folder_keeps_every_screen_of_a_web_app_and_skips_true_duplicates() {
    let app = coordinator(|_| {});
    let profile = app.store().snapshot().last_active_profile();
    let folder = PinNode {
        title: "Mail".into(),
        children: vec![
            link("https://mail.example/mail/u/0/#inbox"),
            link("https://mail.example/mail/u/0/#spam"),
            PinNode {
                title: "Nested".into(),
                children: vec![
                    link("https://mail.example/mail/u/0#inbox"),
                    link("https://search.example/find?q=/"),
                    link("https://search.example/find?q="),
                    link("https://docs.example/page/"),
                    link("https://docs.example/page#"),
                ],
                ..PinNode::default()
            },
        ],
        ..PinNode::default()
    };
    let (tabs, _) = app.import_folder_tree(&profile, &folder, true, &mut 0);
    assert_eq!(tabs, 5);
    let state = app.store().snapshot();
    let mut urls: Vec<&str> = state
        .tabs
        .values()
        .filter(|t| t.profile_id == profile && t.url.contains(".example/"))
        .map(|t| t.url.as_str())
        .collect();
    urls.sort_unstable();
    assert_eq!(
        urls,
        [
            "https://docs.example/page/",
            "https://mail.example/mail/u/0/#inbox",
            "https://mail.example/mail/u/0/#spam",
            "https://search.example/find?q=",
            "https://search.example/find?q=/",
        ]
    );
}
