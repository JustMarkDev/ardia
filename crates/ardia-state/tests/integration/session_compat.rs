use crate::common;
use crate::common::{World, assert_same_document, check_invariants, data_dir_with};
use ardia_state::actions::{Action, NewTab};
use ardia_state::ids::SplitId;
use ardia_state::persistence::DataDir;
use ardia_state::persistence::migrations::WRITTEN_SESSION_VERSION;
use ardia_state::persistence::session::{LoadOptions, SESSION, SessionSource};
use ardia_state::settings::{RETIRED_DEFAULTS, Settings, SettingsMeta};
use ardia_state::store::load_state;
use serde_json::{Value, json};
use std::path::Path;

const FIXTURE: &str = include_str!("../fixtures/session-v12.json");
const FIXTURE_V11: &str = include_str!("../fixtures/session-v11.json");
const NOW: i64 = 1_795_660_000_000;
const REAL_PROFILE: &str = "/tmp/webui-real-profile-copy";

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("the fixture is JSON")
}

fn retire_unchosen_defaults(doc: &mut Value) {
    let defaults = Settings::default();
    let mut meta = SettingsMeta::from_value(doc.get("settingsMeta"));
    for retired in RETIRED_DEFAULTS {
        if meta.inferred.iter().any(|k| k == retired.applied) {
            continue;
        }
        let old = doc["settings"]
            .get(retired.key)
            .is_some_and(|value| retired.old.matches(value));
        if old && !meta.chosen_here(retired.key) {
            doc["settings"][retired.key] = json!(defaults.get(retired.key));
            meta.chosen.retain(|k| k != retired.key);
            meta.inferred.retain(|k| k != retired.key);
        }
        meta.inferred.push(retired.applied.to_owned());
    }
    doc["settingsMeta"]["chosen"] = json!(meta.chosen);
    doc["settingsMeta"]["inferred"] = json!(meta.inferred);
}

fn launch_stamped(doc: &Value, state: &ardia_state::state::BrowserState) -> Value {
    let shown: Vec<String> = state
        .focus_order
        .iter()
        .filter_map(|id| state.windows.get(id))
        .filter_map(|w| w.active_tab_ids.get(&w.profile_id))
        .map(|id| id.as_str().to_owned())
        .collect();
    for id in &shown {
        assert_eq!(
            state.tab(id).map(|t| t.last_active_at),
            Some(NOW),
            "{id} is stamped at launch"
        );
    }
    let mut out = doc.clone();
    out["version"] = json!(WRITTEN_SESSION_VERSION);
    if let Some(settings) = out.get_mut("settings").and_then(Value::as_object_mut) {
        for (key, value) in [
            ("pipCaptionSize", json!(100)),
            ("pipCaptionOpacity", json!(76)),
            ("pipCaptionWeight", json!("medium")),
            ("pipCaptionPosition", json!("bottom")),
            ("pipCaptionLines", json!(2)),
        ] {
            settings.entry(key).or_insert(value);
        }
        settings
            .entry("tabStripMode")
            .or_insert_with(|| json!("classic"));
    }
    retire_unchosen_defaults(&mut out);
    let stamp = |row: &mut Value| {
        let listed = row.get("id").and_then(Value::as_str).map(str::to_owned);
        if listed.is_some_and(|id| shown.contains(&id)) {
            row["lastActiveAt"] = json!(NOW);
        }
    };
    match &mut out["tabs"] {
        Value::Array(rows) => rows.iter_mut().for_each(stamp),
        Value::Object(rows) => rows.values_mut().for_each(stamp),
        _ => {}
    }
    out
}

fn load(
    doc: &Value,
) -> (
    ardia_state::state::BrowserState,
    ardia_state::persistence::session::LoadReport,
    tempfile::TempDir,
) {
    let bytes = serde_json::to_vec(doc).unwrap();
    let (dir, data) = data_dir_with(&[(SESSION, &bytes)]);
    let (state, report, _) = load_state(&data, LoadOptions::default(), NOW);
    (state, report, dir)
}

#[test]
fn a_real_shaped_session_loads_whole_and_saves_back_unchanged() {
    let doc = fixture();
    let (state, report, _dir) = load(&doc);
    assert_eq!(report.source, SessionSource::Primary);
    assert_eq!(report.dropped_rows, 0);
    assert_eq!(report.from_version, Some(12));
    assert_eq!(state.windows.len(), 1);
    assert_eq!(state.tabs.len(), doc["tabs"].as_array().unwrap().len());
    assert_eq!(state.groups.len(), 9);
    assert_eq!(state.profiles.len(), 4);
    assert!(
        state
            .groups
            .values()
            .filter(|g| g.parent_id.is_some())
            .count()
            >= 5,
        "nested pinned groups survive"
    );
    check_invariants(&state);
    assert_same_document(&launch_stamped(&doc, &state), &state.to_session_value());
}

#[test]
fn a_session_with_chosen_system_scroll_bars_saves_back_with_them() {
    let mut doc = fixture();
    doc["settingsMeta"]["chosen"]
        .as_array_mut()
        .unwrap()
        .push(json!("pageScrollBars"));
    let (state, _report, _dir) = load(&doc);
    let saved = state.to_session_value();
    assert_eq!(saved["settings"]["pageScrollBars"], json!("system"));
    assert_same_document(&launch_stamped(&doc, &state), &saved);
}

#[test]
fn a_session_without_an_inferred_list_saves_back_with_every_retired_default_marked() {
    let mut missing = fixture();
    missing["settings"]["unloadProfilesAfter"] = json!("never");
    let mut empty = missing.clone();
    missing["settingsMeta"]
        .as_object_mut()
        .unwrap()
        .remove("inferred");
    empty["settingsMeta"]["inferred"] = json!(null);
    for doc in [missing, empty] {
        let (state, _report, _dir) = load(&doc);
        let saved = state.to_session_value();
        assert_eq!(saved["settings"]["pageScrollBars"], json!("thin"));
        assert_eq!(saved["settings"]["unloadProfilesAfter"], json!("15m"));
        for retired in RETIRED_DEFAULTS {
            assert!(
                state
                    .settings_meta
                    .inferred
                    .iter()
                    .any(|k| k == retired.applied),
                "{} is marked",
                retired.key
            );
        }
        assert_same_document(&launch_stamped(&doc, &state), &saved);
    }
}

#[test]
fn a_version_eleven_session_gains_the_default_containers_on_load() {
    let doc: Value = serde_json::from_str(FIXTURE_V11).expect("the fixture is JSON");
    let (state, report, _dir) = load(&doc);
    assert_eq!(report.from_version, Some(11));
    assert!(state.profiles.values().all(|p| p.containers.len() == 4));
    check_invariants(&state);
}

#[test]
fn a_tab_pointing_at_a_container_its_profile_lacks_loads_on_the_default() {
    let mut doc = fixture();
    doc["tabs"][1]["containerId"] = json!("default-gone");
    doc["tabs"][2]["containerId"] = json!("default-work");
    let (state, _report, _dir) = load(&doc);
    assert_eq!(state.tabs["tab-mwb3icp3gkxs-3"].container_id, None);
    assert_eq!(
        state.tabs["tab-mwb6s6yie4mx-6"]
            .container_id
            .as_ref()
            .map(|c| c.as_str()),
        Some("default-work")
    );
    check_invariants(&state);
}

#[test]
fn a_version_eleven_table_keeps_a_tab_beside_a_stray_row_with_its_id() {
    let mut doc: Value = serde_json::from_str(FIXTURE_V11).expect("the fixture is JSON");
    let rows = doc["tabs"].as_array().unwrap().clone();
    let kept = rows[0]["id"].as_str().unwrap().to_owned();
    let mut table: serde_json::Map<String, Value> = rows
        .into_iter()
        .enumerate()
        .map(|(at, row)| {
            let key = if at == 0 {
                "misfiled".to_owned()
            } else {
                row["id"].as_str().unwrap().to_owned()
            };
            (key, row)
        })
        .collect();
    table.insert("stray".into(), json!({ "id": kept }));
    doc["tabs"] = Value::Object(table);
    let (state, report, _dir) = load(&doc);
    assert_eq!(report.from_version, Some(11));
    assert!(state.tabs.get(kept.as_str()).is_some());
    check_invariants(&state);
}

#[test]
fn table_shaped_rows_stay_tables() {
    let mut doc = fixture();
    for key in ["windows", "tabs", "groups", "splits"] {
        let rows = doc[key].as_array().unwrap().clone();
        doc[key] = Value::Object(
            rows.into_iter()
                .map(|row| (row["id"].as_str().unwrap().to_owned(), row))
                .collect(),
        );
    }
    let (state, report, _dir) = load(&doc);
    assert_eq!(report.dropped_rows, 0);
    assert!(state.persisted.row_tables);
    assert_same_document(&launch_stamped(&doc, &state), &state.to_session_value());
}

#[test]
fn unknown_fields_from_newer_builds_survive_a_save() {
    let mut doc = fixture();
    doc["futureTopLevel"] = json!({"keep": [1, 2, 3]});
    doc["tabs"][0]["futureTabField"] = json!("kept");
    doc["windows"][0]["futureWindowField"] = json!({"nested": true});
    doc["groups"][0]["futureGroupField"] = json!(7);
    doc["profiles"]["default"]["futureProfileField"] = json!(null);
    doc["settings"]["futureSetting"] = json!("on");
    doc["closedTabs"][0]["tab"]["futureSnapshotField"] = json!(1.5);
    let (state, report, _dir) = load(&doc);
    assert_eq!(report.dropped_rows, 0);
    assert_same_document(&launch_stamped(&doc, &state), &state.to_session_value());
}

#[test]
fn a_retired_compact_control_pill_setting_loads_and_is_dropped_on_save() {
    let mut doc = fixture();
    doc["settings"]["compactCliPill"] = json!(true);
    let (state, report, _dir) = load(&doc);
    assert_eq!(report.dropped_rows, 0);
    let saved = state.to_session_value();
    assert!(saved["settings"].get("compactCliPill").is_none());
    doc["settings"]
        .as_object_mut()
        .unwrap()
        .remove("compactCliPill");
    assert_same_document(&launch_stamped(&doc, &state), &saved);
}

#[test]
fn missing_fields_take_their_defaults() {
    let doc = json!({
        "version": 11,
        "windows": [{"id": "w-1", "profileId": "default", "tabIds": ["tab-1", "tab-2"], "activeTabIds": {}}, {"id": "w-2", "tabIds": ["tab-3"]}],
        "tabs": [
            {"id": "tab-1", "windowId": "w-1", "profileId": "default", "url": "https://a.example/"},
            {"id": "tab-2", "windowId": "w-1", "profileId": "default", "url": ""},
            {"id": "tab-3", "windowId": "w-2", "profileId": "default", "url": ""}
        ]
    });
    let (state, report, _dir) = load(&doc);
    assert_eq!(
        report.dropped_rows, 2,
        "the refused window row and the tab it took along both count as lost"
    );
    assert!(
        !state.tabs.contains_key("tab-3"),
        "tabs of a refused window go with it"
    );
    let w = &state.windows["w-1"];
    assert_eq!(w.tab_ids.len(), 2);
    assert_eq!(
        state.active_tab("w-1").map(|t| t.id.as_str()),
        Some("tab-1")
    );
    assert_eq!(state.tabs["tab-1"].zoom, 1.0);
    assert_eq!(state.profiles.len(), 1);
    check_invariants(&state);
}

#[test]
fn hostile_rows_are_dropped_one_by_one() {
    let mut doc = fixture();
    let window = doc["windows"][0]["id"].clone();
    let tabs = doc["tabs"].as_array_mut().unwrap();
    let good = tabs.len();
    tabs.push(json!({"id": "__proto__", "windowId": window, "profileId": "default", "url": ""}));
    tabs.push(json!({"id": "tab-x", "windowId": 7, "profileId": "default", "url": ""}));
    tabs.push(json!({"id": "tab-y", "profileId": "default", "url": ["not", "a", "string"]}));
    tabs.push(json!("just a string"));
    doc["profiles"]["constructor"] = json!({"id": "constructor", "name": "evil"});
    doc["windowOrder"] = json!(["__proto__", 12, null]);
    doc["closedTabs"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind": "tab", "id": 5}));
    let (state, report, _dir) = load(&doc);
    assert_eq!(report.dropped_rows, 6);
    assert_eq!(state.tabs.len(), good);
    assert!(!state.profiles.contains_key("constructor"));
    check_invariants(&state);
}

#[test]
fn nonsense_values_inside_good_rows_fall_back_quietly() {
    let mut doc = fixture();
    doc["tabs"][0]["zoom"] = json!("huge");
    doc["tabs"][0]["muted"] = json!("yes");
    doc["tabs"][0]["lastActiveAt"] = json!(-1e308);
    doc["windows"][0]["frame"] = json!([0, 0, -5, "tall"]);
    doc["settings"]["sidebarWidth"] = json!("1e309");
    doc["settings"]["tabLayout"] = json!({"nested": "object"});
    let (state, report, _dir) = load(&doc);
    assert_eq!(report.dropped_rows, 0);
    let first = doc["tabs"][0]["id"].as_str().unwrap();
    assert_eq!(state.tabs[first].zoom, 1.0);
    assert!(!state.tabs[first].muted);
    assert_eq!(state.windows.values().next().unwrap().frame, None);
    assert_eq!(
        state.settings.sidebar_width,
        ardia_state::settings::Settings::default().sidebar_width
    );
    check_invariants(&state);
}

#[test]
fn sessions_survive_actions_and_a_reload() {
    let doc = fixture();
    let (state, _, _dir) = load(&doc);
    let mut w = World::from_state(state);
    let win = w.state.window_order[0].clone();
    let tab = w
        .act(Action::NewTab {
            window: win.clone(),
            tab: NewTab {
                url: Some("rust lang".into()),
                ..NewTab::default()
            },
        })
        .tab
        .unwrap();
    w.close(&[&tab]);
    w.act(Action::ReopenClosed {
        window: Some(win.clone()),
    });
    let pinned = w.order(&win)[0].clone();
    w.act(Action::ActivateTab { tab: pinned });
    check_invariants(&w.state);
    let again = common::reloaded(&w.state, NOW + 1);
    check_invariants(&again);
    assert_eq!(
        again.session_json(),
        common::reloaded(&again, NOW + 1).session_json()
    );
}

fn without_settings_added_since(copy: &Value, mut saved: Value) -> Value {
    let known: Vec<String> = copy["settings"]
        .as_object()
        .map(|settings| settings.keys().cloned().collect())
        .unwrap_or_default();
    if let Some(settings) = saved["settings"].as_object_mut() {
        settings.retain(|key, _| known.contains(key));
    }
    saved
}

#[test]
fn settings_added_after_a_profile_copy_dont_count_as_a_change() {
    let copy = serde_json::json!({ "settings": { "kept": 1 }, "tabs": [] });
    let saved = serde_json::json!({ "settings": { "kept": 1, "newer": true }, "tabs": [] });
    assert_eq!(without_settings_added_since(&copy, saved), copy);
    let changed = serde_json::json!({ "settings": { "kept": 2, "newer": true }, "tabs": [] });
    assert_ne!(without_settings_added_since(&copy, changed), copy);
}

fn copy_real_profile(names: &[&str]) -> Option<(tempfile::TempDir, DataDir)> {
    let source = Path::new(REAL_PROFILE);
    if !source.join(SESSION).exists() {
        eprintln!("skipping: no real profile copy at {REAL_PROFILE}");
        return None;
    }
    let dir = tempfile::tempdir().unwrap();
    for name in names {
        if source.join(name).exists() {
            std::fs::copy(source.join(name), dir.path().join(name)).unwrap();
        }
    }
    let data = DataDir::new(dir.path());
    Some((dir, data))
}

#[test]
fn the_owners_real_profile_round_trips_when_present() {
    let Some((_dir, data)) = copy_real_profile(&[
        SESSION,
        "downloads.json",
        "bookmarks-cache.json",
        "air-traffic.json",
    ]) else {
        return;
    };
    let original: Value =
        serde_json::from_slice(&std::fs::read(data.root().join(SESSION)).unwrap()).unwrap();
    let (state, report, _) = load_state(&data, LoadOptions::default(), NOW);
    assert_eq!(report.source, SessionSource::Primary);
    assert_eq!(report.dropped_rows, 0);
    check_invariants(&state);
    let expected = launch_stamped(&original, &state);
    assert_same_document(
        &expected,
        &without_settings_added_since(&expected, state.to_session_value()),
    );
    let downloads: Value =
        serde_json::from_slice(&std::fs::read(data.root().join("downloads.json")).unwrap())
            .unwrap();
    assert_eq!(
        state.downloads.len(),
        downloads["downloads"].as_array().map_or(0, Vec::len)
    );
    let mut w = World::from_state(state);
    let win = w.state.window_order[0].clone();
    for _ in 0..20 {
        w.act(Action::CycleTab {
            window: win.clone(),
            delta: 1,
        });
    }
    w.act(Action::ClearUnpinned {
        window: win.clone(),
    });
    if w.state.cleared.contains_key(&win) {
        w.act(Action::UndoClear { window: win });
    }
    check_invariants(&w.state);
}

#[test]
fn a_clear_that_closes_nothing_leaves_nothing_to_undo() {
    let mut w = World::new();
    let win = w.open();
    w.act(Action::ClearUnpinned {
        window: win.clone(),
    });
    assert!(!w.state.cleared.contains_key(&win));
    assert!(w.try_act(Action::UndoClear { window: win }).is_err());
    check_invariants(&w.state);
}

#[test]
fn the_owners_backup_restores_a_broken_session_when_present() {
    let Some((_dir, data)) = copy_real_profile(&["session-backup-1.json"]) else {
        return;
    };
    std::fs::write(data.root().join(SESSION), b"{\"version\": 11, \"tabs\": [").unwrap();
    let backup: Value =
        serde_json::from_slice(&std::fs::read(data.root().join("session-backup-1.json")).unwrap())
            .unwrap();
    let (state, report, _) = load_state(&data, LoadOptions::default(), NOW);
    assert!(
        matches!(report.source, SessionSource::Backup { .. }),
        "{report:?}"
    );
    assert_eq!(report.problem, Some("invalid"));
    assert_eq!(
        state.tabs.len(),
        backup["session"]["tabs"].as_array().map_or_else(
            || backup["session"]["tabs"].as_object().map_or(0, |o| o.len()),
            Vec::len
        )
    );
    check_invariants(&state);
}

#[test]
fn a_split_naming_one_tab_twice_is_not_restored() {
    let mut doc = fixture();
    let window = doc["windows"][0]["id"].clone();
    let pane = |tab: &str| json!({"size": 0.5, "tabId": tab});
    doc["splits"] = json!([{"id": "sp", "windowId": window, "orientation": "horizontal", "slots": [
        pane("tab-mwwc6vmmx98j-6a"), {"size": 0.5, "stack": ["tab-mwwc6vmmx98j-5y", "tab-mwwc6vmmx98j-6a"]}
    ]}]);
    doc["closedTabs"] = json!([]);
    doc["closedWindows"][0]["splits"] =
        json!([{"orientation": "horizontal", "slots": [pane("0"), pane("0")]}]);
    let (state, _report, _dir) = load(&doc);
    check_invariants(&state);
    assert!(state.splits.is_empty());
    let mut w = World::from_state(state);
    w.act(Action::ReopenClosed { window: None });
    check_invariants(&w.state);
}

#[test]
fn a_split_saved_with_sizes_over_one_restores_as_shares_of_one() {
    for (weights, widths) in [
        ([3.0, 1.0], [0.75, 0.25]),
        ([1.0, 1.0000000000000002e-6], [0.5, 0.5]),
    ] {
        let mut doc = fixture();
        let window = doc["windows"][0]["id"].clone();
        doc["splits"] = json!([{"id": "sp", "windowId": window, "orientation": "horizontal", "slots": [
            {"size": weights[0], "tabId": "tab-mwwc6vmmx98j-6a"}, {"size": weights[1], "tabId": "tab-mwwc6vmmx98j-5y"}
        ]}]);
        let (state, _report, _dir) = load(&doc);
        let panes = state.splits[&SplitId::new("sp")].pane_boxes();
        let actual: Vec<_> = panes.iter().map(|(_, rect)| rect.width).collect();
        assert_eq!(actual, widths, "stored weights {weights:?}");
    }
}

#[test]
fn an_active_tab_dropped_as_an_orphan_falls_back_to_a_surviving_tab() {
    let mut doc = fixture();
    let window = doc["windows"][0]["id"].as_str().unwrap().to_owned();
    let profile = doc["windows"][0]["profileId"].as_str().unwrap().to_owned();
    doc["tabs"].as_array_mut().unwrap().push(json!({
        "id": "tab-orphan",
        "windowId": window,
        "profileId": profile,
        "url": "https://example.com/",
    }));
    doc["windows"][0]["activeTabIds"][&profile] = json!("tab-orphan");
    doc["windows"][0]["activeTabIds"]["default"] = json!("tab-orphan");
    let (state, report, _dir) = load(&doc);
    assert_eq!(report.dropped_rows, 1);
    assert!(state.tab("tab-orphan").is_none());
    let w = state.window(&window).unwrap();
    let active = state
        .active_tab(&window)
        .expect("a surviving tab is active");
    assert_eq!(active.profile_id.as_str(), profile);
    assert!(w.tab_ids.contains(&active.id));
    for (p, t) in &w.active_tab_ids {
        let tab = state
            .tab(t.as_str())
            .expect("every remembered active tab survives");
        assert_eq!(&tab.profile_id, p);
        assert!(w.tab_ids.contains(t));
    }
    check_invariants(&state);
}

#[test]
fn windows_saved_against_the_auto_hide_setting_are_counted_when_restored() {
    let mut doc = fixture();
    doc["settings"]["autoHideTabs"] = json!(true);
    doc["windows"][0]["sidebarOpen"] = json!(true);
    let (_, report, _dir) = load(&doc);
    assert_eq!(report.windows_realigned_to_auto_hide_tabs, 1);

    doc["windows"][0]["sidebarOpen"] = json!(false);
    let (_, report, _dir) = load(&doc);
    assert_eq!(report.windows_realigned_to_auto_hide_tabs, 0);

    doc["windows"][0]["sidebarOpen"] = json!(true);
    doc["windows"][0]["autoHideTabs"] = json!(false);
    let (_, report, _dir) = load(&doc);
    assert_eq!(report.windows_realigned_to_auto_hide_tabs, 0);

    doc["windows"][0]
        .as_object_mut()
        .expect("a window row")
        .remove("autoHideTabs");
    doc["settings"]["restoreSession"] = json!(false);
    let (_, report, _dir) = load(&doc);
    assert_eq!(report.windows_realigned_to_auto_hide_tabs, 0);
}

#[test]
fn a_session_the_loader_would_open_as_primary_is_usable_from_its_bytes() {
    let doc = fixture();
    let bytes = serde_json::to_vec(&doc).unwrap();
    assert_eq!(
        ardia_state::persistence::session::usable_session(&bytes),
        Ok(12)
    );
    let (_, report, _dir) = load(&doc);
    assert_eq!(report.source, SessionSource::Primary);
    for broken in [
        &b"not json"[..],
        b"[]",
        br#"{"version":99,"windows":[]}"#,
        br#"{"version":11,"windows":"rows"}"#,
    ] {
        assert!(
            ardia_state::persistence::session::usable_session(broken).is_err(),
            "{}",
            String::from_utf8_lossy(broken)
        );
    }
}
