#![allow(dead_code)]

use ardia_storage::{Snapshot, Store};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

pub fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ardia-state/tests/fixtures")
        .join(name)
}

pub fn object(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        other => panic!("expected an object, got {other}"),
    }
}

pub fn tab(id: &str, window: &str, profile: &str, n: usize) -> Value {
    json!({
        "createdAt": 1_795_624_553_244i64 + n as i64,
        "customIcon": null,
        "customTitle": null,
        "engine": "chromium",
        "favicon": format!("https://site-{}.example/favicon.ico", n % 97),
        "id": id,
        "lastActiveAt": 1_795_647_654_709i64 + n as i64,
        "muted": false,
        "openerId": null,
        "page": {"kind": "idle"},
        "pin": null,
        "pinnedUrl": null,
        "profileId": profile,
        "restoredAt": 1_795_624_553_244i64,
        "title": format!("Title {n} about topic {}", n % 13),
        "url": format!("https://site-{}.example/page-{n}?q={}", n % 97, n * 7),
        "windowId": window,
        "zoom": 1
    })
}

pub struct Shape {
    pub windows: usize,
    pub profiles: usize,
    pub tabs: usize,
    pub groups: usize,
}

pub fn session(shape: &Shape) -> Map<String, Value> {
    let profiles: Vec<String> = (0..shape.profiles).map(|p| format!("p-{p}")).collect();
    let windows: Vec<String> = (0..shape.windows).map(|w| format!("w-{w}")).collect();
    let mut tabs = Vec::new();
    let mut window_tabs: Vec<Vec<String>> = vec![Vec::new(); shape.windows];
    let mut tab_homes = Vec::new();
    for n in 0..shape.tabs {
        let w = n % shape.windows;
        let p = (n / shape.windows) % shape.profiles;
        let id = format!("tab-{n}");
        tabs.push(tab(&id, &windows[w], &profiles[p], n));
        window_tabs[w].push(id.clone());
        tab_homes.push((id, w, p));
    }
    let mut groups = Vec::new();
    let per_group = shape
        .tabs
        .checked_div(shape.groups.max(1) * 2)
        .unwrap_or(0)
        .max(1);
    for g in 0..shape.groups {
        let (_, w, p) = &tab_homes[(g * per_group * 2) % tab_homes.len().max(1)];
        let members: Vec<String> = tab_homes
            .iter()
            .filter(|(_, tw, tp)| tw == w && tp == p)
            .skip((g / (shape.windows * shape.profiles).max(1)) * per_group)
            .take(per_group)
            .map(|(id, _, _)| id.clone())
            .collect();
        groups.push(json!({
            "collapsed": g % 2 == 0,
            "color": null,
            "createdAt": 1_795_624_452_667i64,
            "icon": null,
            "id": format!("g-{g}"),
            "name": format!("Group {g}"),
            "pinned": false,
            "profileId": profiles[*p],
            "tabIds": members,
            "windowId": windows[*w],
        }));
    }
    let window_rows: Vec<Value> = windows
        .iter()
        .enumerate()
        .map(|(w, id)| {
            let active: Map<String, Value> = profiles
                .iter()
                .filter_map(|p| {
                    tab_homes
                        .iter()
                        .find(|(_, tw, tp)| *tw == w && &profiles[*tp] == p)
                        .map(|(t, _, _)| (p.clone(), Value::String(t.clone())))
                })
                .collect();
            json!({
                "activeTabIds": active,
                "createdAt": 1_795_624_452_665i64,
                "frame": [0, 90, 1512, 859],
                "id": id,
                "kind": "main",
                "profileId": profiles[0],
                "tabIds": window_tabs[w],
            })
        })
        .collect();
    let profile_rows: Map<String, Value> = profiles
        .iter()
        .map(|p| {
            (
                p.clone(),
                json!({"id": p, "name": format!("Space {p}"), "icon": "star"}),
            )
        })
        .collect();
    object(json!({
        "cleanedTabs": [],
        "closedGroups": [],
        "closedTabs": [],
        "closedWindows": [],
        "deletedGroups": [],
        "focusedWindowId": windows.first(),
        "groups": groups,
        "lastProfileId": profiles[0],
        "orphanedProfileData": [],
        "parkedPins": {},
        "pinChoices": {},
        "pinSync": {},
        "profileOrder": profiles,
        "profiles": profile_rows,
        "settings": {"restoreSession": true, "tabLayout": "sidebar"},
        "settingsMeta": {},
        "splits": [],
        "tabs": tabs,
        "topAppsMerged": "",
        "version": 12,
        "windowOrder": windows,
        "windows": window_rows,
    }))
}

pub fn store_with(dir: &Path, doc: &Map<String, Value>) -> Store {
    let mut store = Store::open(&dir.join("session.db")).expect("open store");
    store.import(&Snapshot::from_document(doc)).expect("import");
    store
}
