use crate::import_readers::fixture;
use crate::import_run::cases::{
    apply, apply_counted, chrome, coordinator, coordinator_and_engine, plan_for, stage,
};
use crate::import_run::*;
use ardia_ui::host_data::ImportPlan;
use serde_json::{Value, json};
use std::sync::{Arc, atomic::AtomicBool};

#[test]
fn firefox_notes_the_container_and_private_cookies_it_left_behind() {
    let plan = plan_for(
        "firefox",
        "home/Library/Application Support/Firefox/Profiles/abcd1234.default-release",
        &["cookies"],
    );
    let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
    assert!(
        read[0]
            .notes
            .contains(&"3 cookies from containers or private windows weren't imported.".to_owned()),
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
    let read =
        || read_plan_reading(&arc(), None, &AtomicBool::new(false), None, false, &|| None).unwrap();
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
    let _client = crate::telemetry::test_client::start_isolated(true);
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
