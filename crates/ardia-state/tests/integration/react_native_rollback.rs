use crate::common::{World, assert_same_document, check_invariants, data_dir_with};
use ardia_state::ContainerId;
use ardia_state::actions::Action;
use ardia_state::persistence::DataDir;
use ardia_state::persistence::session::{
    LoadOptions, MIGRATION_BACKUP, SESSION, SessionFiles, SessionSource,
};
use ardia_state::profiles::ColorChoice;
use ardia_state::state::BrowserState;
use ardia_state::store::load_state;
use serde_json::{Value, json};

const REACT_NATIVE_SESSION: &str = include_str!("../fixtures/session-v11.json");
const NEWEST_SESSION_THE_REACT_NATIVE_APP_READS: u64 = 11;
const NOW: i64 = 1_795_660_000_000;
const OPENED_IN_GPUI: &str = "http://127.0.0.1:49233/page3.html";

fn react_native_document() -> Value {
    serde_json::from_str(REACT_NATIVE_SESSION).expect("the fixture is JSON")
}

fn saved(data: &DataDir) -> Value {
    let bytes = data
        .read(SESSION, 64 * 1024 * 1024)
        .expect("session.json reads")
        .expect("session.json exists");
    serde_json::from_slice(&bytes).expect("session.json is JSON")
}

fn the_react_native_app_restores(doc: &Value) -> bool {
    doc["version"]
        .as_u64()
        .is_some_and(|v| v <= NEWEST_SESSION_THE_REACT_NATIVE_APP_READS)
}

fn launch(data: &DataDir, now: i64) -> (World, SessionFiles) {
    let (state, report, files) = load_state(data, LoadOptions::default(), now);
    assert_eq!(report.source, SessionSource::Primary, "{report:?}");
    assert_eq!(report.dropped_rows, 0, "{report:?}");
    assert!(!report.newer_build, "{report:?}");
    check_invariants(&state);
    let mut world = World::from_state(state);
    world.now = now;
    (world, files)
}

fn quit(world: &World, files: &mut SessionFiles) {
    files
        .save(&world.state.session_json(), world.now)
        .expect("the session saves");
}

fn tab_urls(doc: &Value) -> Vec<String> {
    doc["tabs"]
        .as_array()
        .expect("listed tabs")
        .iter()
        .map(|t| t["url"].as_str().unwrap_or_default().to_owned())
        .collect()
}

fn pinned(doc: &Value) -> Vec<(String, Value)> {
    doc["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| !t["pin"].is_null())
        .map(|t| (t["id"].as_str().unwrap().to_owned(), t["pin"].clone()))
        .collect()
}

fn asleep(doc: &Value) -> Vec<String> {
    doc["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["page"]["kind"] == json!("asleep"))
        .map(|t| t["id"].as_str().unwrap().to_owned())
        .collect()
}

fn focused_window(state: &BrowserState) -> ardia_state::ids::WindowId {
    state.focus_order.first().cloned().expect("a window")
}

#[test]
fn a_tab_opened_in_the_gpui_app_is_in_the_session_the_react_native_app_restores() {
    let original = react_native_document();
    let bytes = serde_json::to_vec(&original).unwrap();
    let (_dir, data) = data_dir_with(&[(SESSION, &bytes)]);

    let (mut gpui, mut files) = launch(&data, NOW);
    let window = focused_window(&gpui.state);
    let opened = gpui.open_tab(&window, OPENED_IN_GPUI);
    quit(&gpui, &mut files);

    let written = saved(&data);
    assert!(
        the_react_native_app_restores(&written),
        "the React Native app sets a session.json stamped {} aside and restores an older backup without \
         {OPENED_IN_GPUI}, so keep new session fields additive and the written version at the one it reads",
        written["version"]
    );
    assert!(tab_urls(&written).contains(&OPENED_IN_GPUI.to_owned()));
    assert!(
        written["windows"][0]["tabIds"]
            .as_array()
            .unwrap()
            .contains(&json!(opened.as_str()))
    );
    assert_eq!(pinned(&written), pinned(&original));
    assert_eq!(asleep(&written), asleep(&original));
    assert_eq!(written["profileOrder"], original["profileOrder"]);
    assert_eq!(written["groups"], original["groups"]);
    for key in ["appearance", "sidebarWidth", "newTabPosition"] {
        assert_eq!(written["settings"][key], original["settings"][key], "{key}");
    }
    for (id, profile) in original["profiles"].as_object().unwrap() {
        assert_eq!(written["profiles"][id]["name"], profile["name"], "{id}");
    }
}

#[test]
fn the_gpui_app_reopens_its_own_session_whole_without_a_migration_backup() {
    let bytes = serde_json::to_vec(&react_native_document()).unwrap();
    let (_dir, data) = data_dir_with(&[(SESSION, &bytes)]);

    let (mut first, mut files) = launch(&data, NOW);
    let window = focused_window(&first.state);
    let home = first.state.windows[&window].profile_id.clone();
    first.act(Action::CreateContainer {
        profile: home.clone(),
        name: "Travel".into(),
        color: ColorChoice::default(),
        icon: Some("airplane".into()),
    });
    let travel: ContainerId = first.state.profiles[&home]
        .containers
        .last()
        .expect("the new container")
        .id
        .clone();
    let opened = first.open_tab(&window, OPENED_IN_GPUI);
    first.act(Action::MoveTabToContainer {
        tab: opened.clone(),
        container: Some(travel.clone()),
    });
    quit(&first, &mut files);
    let after_first = saved(&data);
    let backups = data.list(MIGRATION_BACKUP);

    let (second, mut files) = launch(&data, NOW + 60_000);
    assert_eq!(
        second.state.tabs[opened.as_str()].container_id.as_ref(),
        Some(&travel)
    );
    assert_eq!(second.state.profiles[&home].containers.len(), 5);
    quit(&second, &mut files);
    assert_eq!(
        data.list(MIGRATION_BACKUP),
        backups,
        "reopening a session this build wrote is not a migration"
    );
    let mut expected = after_first;
    expected["tabs"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .filter(|t| {
            second
                .state
                .tab(t["id"].as_str().unwrap())
                .is_some_and(|tab| tab.last_active_at == NOW + 60_000)
        })
        .for_each(|t| t["lastActiveAt"] = json!(NOW + 60_000));
    assert_same_document(&expected, &saved(&data));
}

#[test]
fn going_back_to_the_gpui_app_after_the_react_native_app_keeps_everything() {
    let bytes = serde_json::to_vec(&react_native_document()).unwrap();
    let (_dir, data) = data_dir_with(&[(SESSION, &bytes)]);

    let (mut gpui, mut files) = launch(&data, NOW);
    let window = focused_window(&gpui.state);
    gpui.open_tab(&window, OPENED_IN_GPUI);
    quit(&gpui, &mut files);

    let mut react_native_save = saved(&data);
    for profile in react_native_save["profiles"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        profile.as_object_mut().unwrap().remove("containers");
    }
    react_native_save["settings"]
        .as_object_mut()
        .unwrap()
        .remove("containerIndicator");
    data.write_atomic(SESSION, react_native_save.to_string().as_bytes())
        .unwrap();

    let (again, _files) = launch(&data, NOW + 120_000);
    assert!(again.state.tabs.values().any(|t| t.url == OPENED_IN_GPUI));
    assert!(
        again
            .state
            .profiles
            .values()
            .all(|p| p.containers.len() == 4),
        "profiles the React Native app saved without containers get the defaults back"
    );
    assert_eq!(
        pinned(&again.state.to_session_value()),
        pinned(&react_native_save)
    );
}

#[test]
fn a_session_a_container_build_stamped_twelve_still_opens_whole() {
    let mut doc = react_native_document();
    doc["version"] = json!(12);
    let bytes = serde_json::to_vec(&doc).unwrap();
    let (_dir, data) = data_dir_with(&[(SESSION, &bytes)]);
    let (gpui, mut files) = launch(&data, NOW);
    quit(&gpui, &mut files);
    assert!(the_react_native_app_restores(&saved(&data)));
}
