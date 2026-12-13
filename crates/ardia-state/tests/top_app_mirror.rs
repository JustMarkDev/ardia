mod common;

use std::sync::Arc;

use ardia_state::actions::Action;
use ardia_state::model::TabPin;
use ardia_state::persistence::session::{LoadOptions, session_from_doc};
use ardia_state::profiles::Profile;
use ardia_state::{BrowserState, ProfileId, WindowId};
use common::{World, check_invariants};
use serde_json::Value;

const T1: i64 = 1_800_000_000_000;

fn tiles(state: &BrowserState, window: &WindowId) -> Vec<String> {
    state.windows[window]
        .tab_ids
        .iter()
        .map(|id| &state.tabs[id])
        .filter(|t| t.pin.as_ref().is_some_and(TabPin::is_tile))
        .map(|t| t.pinned_url.clone().unwrap_or_else(|| t.url.clone()))
        .collect()
}

fn profile_tiles(state: &BrowserState, window: &WindowId, profile: &ProfileId) -> Vec<String> {
    state.windows[window]
        .tab_ids
        .iter()
        .map(|id| &state.tabs[id])
        .filter(|t| &t.profile_id == profile && t.pin.as_ref().is_some_and(TabPin::is_tile))
        .map(|t| t.pinned_url.clone().unwrap_or_else(|| t.url.clone()))
        .collect()
}

fn pin_tile(w: &mut World, window: &WindowId, url: &str) {
    let tab = w.open_tab(window, url);
    w.act(Action::SetPin {
        tab,
        pin: Some(TabPin::TILE),
    });
}

fn without_tiles_in(state: &BrowserState, window: &WindowId) -> BrowserState {
    let Value::Object(mut doc) = state.to_session_value() else {
        panic!("session is not an object");
    };
    let mut dropped: Vec<String> = Vec::new();
    if let Some(Value::Array(tabs)) = doc.get_mut("tabs") {
        tabs.retain(|t| {
            let here = t.get("windowId").and_then(Value::as_str) == Some(window.as_str());
            let tile = t
                .get("pin")
                .and_then(|p| p.get("as"))
                .and_then(Value::as_str)
                == Some("tile");
            if here && tile {
                dropped.extend(t.get("id").and_then(Value::as_str).map(str::to_owned));
            }
            !(here && tile)
        });
    }
    if let Some(Value::Array(windows)) = doc.get_mut("windows") {
        for w in windows.iter_mut() {
            if let Some(Value::Array(ids)) = w.get_mut("tabIds") {
                ids.retain(|id| {
                    !id.as_str()
                        .is_some_and(|id| dropped.iter().any(|d| d == id))
                });
            }
        }
    }
    assert!(!dropped.is_empty(), "the second window had tiles to drop");
    let (data, _) = session_from_doc(doc, LoadOptions::default());
    BrowserState::from_session(data, T1)
}

#[test]
fn a_window_saved_without_the_profiles_top_apps_gets_them_at_load() {
    let mut w = World::new();
    let a = w.open();
    let b = w.open();
    pin_tile(&mut w, &a, "https://mail.example/");
    assert_eq!(tiles(&w.state, &b), tiles(&w.state, &a));
    let source = w.state.windows[&a]
        .tab_ids
        .iter()
        .find(|id| w.state.tabs[*id].pin.is_some())
        .cloned()
        .expect("the tile");
    w.act(Action::UpdatePage {
        tab: source,
        update: ardia_state::actions::PageUpdate {
            favicon: Some(Some("https://mail.example/favicon.ico".into())),
            ..Default::default()
        },
    });
    let loaded = without_tiles_in(&w.state, &b);
    let copy = loaded.windows[&b]
        .tab_ids
        .iter()
        .map(|id| &loaded.tabs[id])
        .find(|t| t.pin.is_some())
        .expect("the copied tile");
    assert_eq!(
        copy.favicon.as_deref(),
        Some("https://mail.example/favicon.ico"),
        "the copy keeps the tile's icon"
    );
    assert_eq!(tiles(&loaded, &b), ["https://mail.example/"]);
    assert_eq!(tiles(&loaded, &a), ["https://mail.example/"]);
    check_invariants(&loaded);
}

fn with_work_profile() -> (World, ProfileId) {
    let w = World::new();
    let work = ProfileId::new("work");
    let mut s = w.state;
    let mut p = Profile::new(work.clone(), "Work", ardia_theme::ProfileColor::Plum, 0);
    p.share_top_apps = true;
    p.data_id = Some(ProfileId::default_profile().to_string());
    Arc::make_mut(&mut s.profiles).insert(work.clone(), Arc::new(p));
    Arc::make_mut(&mut s.profile_order).push(work.clone());
    (World::from_state(s), work)
}

fn share_top_apps(w: &mut World) {
    w.act(Action::UpdateProfile {
        profile: ProfileId::default_profile(),
        patch: ardia_state::actions::ProfilePatch {
            share_top_apps: Some(true),
            ..Default::default()
        },
    });
}

#[test]
fn reopening_the_last_window_keeps_shared_top_apps_before_switching_spaces() {
    let (mut w, work) = with_work_profile();
    let personal = w.default_profile();
    let window = w.open();
    w.open_tab(&window, "https://personal.example/");
    share_top_apps(&mut w);
    w.act(Action::SwitchProfile {
        window: window.clone(),
        profile: work.clone(),
    });
    pin_tile(&mut w, &window, "https://mail.example/");
    let tile = w.active(&window);
    assert_eq!(w.state.tabs[&tile].pin, Some(TabPin::TILE));
    let regular = w.open_tab(&window, "https://work.example/");
    for tab in [regular, tile] {
        let mut w = World::from_state(w.state.clone());
        w.act(Action::ActivateTab { tab });
        let active = w.active_url(&window);
        w.act(Action::CloseWindow {
            window: window.clone(),
        });
        let Value::Object(doc) = w.state.to_session_value() else {
            panic!()
        };
        let (data, dropped) = session_from_doc(doc, LoadOptions::default());
        assert_eq!(dropped, 0);
        let mut w = World::from_state(BrowserState::from_session(data, T1));
        let restored = w.act(Action::OpenLastWindowOrNew).window.unwrap();
        assert_eq!(w.state.windows[&restored].profile_id, work);
        assert_eq!(w.active_url(&restored), active);
        for profile in [&work, &personal] {
            assert_eq!(
                profile_tiles(&w.state, &restored, profile),
                ["https://mail.example/"]
            );
        }
        check_invariants(&w.state);
    }
}

#[test]
fn profiles_sharing_top_apps_copy_tiles_to_each_other() {
    let (mut w, work_profile) = with_work_profile();
    let home = w.open();
    let work = w.open();
    w.act(Action::SwitchProfile {
        window: work.clone(),
        profile: work_profile.clone(),
    });
    pin_tile(&mut w, &home, "https://mail.example/");
    assert!(profile_tiles(&w.state, &work, &work_profile).is_empty());
    share_top_apps(&mut w);
    assert_eq!(w.state.persisted.top_apps_merged, "default,work");
    assert_eq!(
        profile_tiles(&w.state, &work, &work_profile),
        ["https://mail.example/"],
        "turning sharing on copies the tiles"
    );
    w.act(Action::SwitchProfile {
        window: work.clone(),
        profile: work_profile,
    });
    let news = w.open_tab(&work, "https://news.example/");
    w.act(Action::SetPin {
        tab: news,
        pin: Some(TabPin::TILE),
    });
    assert_eq!(
        profile_tiles(&w.state, &home, &ProfileId::default_profile()),
        ["https://mail.example/", "https://news.example/"],
        "a tile pinned in one profile reaches the other"
    );
    check_invariants(&w.state);
}

#[test]
fn sync_writes_leave_joined_circles_alone_and_mirrors_are_counted() {
    let (mut w, work_profile) = with_work_profile();
    let home = w.open();
    let work = w.open();
    w.act(Action::SwitchProfile {
        window: work.clone(),
        profile: work_profile.clone(),
    });
    share_top_apps(&mut w);
    let mirrored = ardia_state::telemetry_hooks::held_top_apps_sharing();
    let news = w.open_tab(&home, "https://news.example/");
    ardia_state::sync_writes::from_sync(|| {
        w.act(Action::SetPin {
            tab: news,
            pin: Some(TabPin::TILE),
        });
    });
    assert!(
        profile_tiles(&w.state, &work, &work_profile).is_empty(),
        "a tile synced into one profile is not copied again"
    );
    let mail = w.open_tab(&home, "https://mail.example/");
    w.act(Action::SetPin {
        tab: mail,
        pin: Some(TabPin::TILE),
    });
    assert!(
        profile_tiles(&w.state, &work, &work_profile).contains(&"https://mail.example/".to_owned()),
        "a tile pinned here still reaches the other profile"
    );
    let after = ardia_state::telemetry_hooks::held_top_apps_sharing();
    assert!(
        after.len() > mirrored.len() || after.len() == ardia_state::telemetry_hooks::MAX_HELD,
        "the copy is counted"
    );
    let last = after
        .iter()
        .rev()
        .find(|(event, _)| *event == "top_apps_mirrored")
        .expect("a mirror record");
    assert_eq!(last.1["from_sync"], Value::Bool(false));
    check_invariants(&w.state);
}

#[test]
fn a_synced_emptied_park_stays_as_an_empty_park() {
    let (mut w, work_profile) = with_work_profile();
    let home = w.open();
    share_top_apps(&mut w);
    pin_tile(&mut w, &home, "https://mail.example/");
    assert!(
        w.state.persisted.parked_pins.contains_key(&work_profile),
        "the unshown profile keeps its tiles parked"
    );
    let prev = w.state.clone();
    let mut next = prev.clone();
    Arc::make_mut(&mut next.persisted)
        .parked_pins
        .shift_remove(&work_profile);
    let ids = ardia_state::ids::IdGen::with_launch("park");
    let synced = ardia_state::sync_writes::from_sync(|| next.settled_after(&prev, T1, &ids));
    let park = synced
        .persisted
        .parked_pins
        .get(&work_profile)
        .expect("the emptied park is kept");
    assert!(park.tabs.is_empty() && park.groups.is_empty());
}

#[test]
fn pinned_group_edits_cannot_erase_shared_top_apps_from_another_window() {
    for missing in [9, 1, 2] {
        pinned_group_edits_with_missing_tiles(missing);
    }
}

fn pinned_group_edits_with_missing_tiles(missing: usize) {
    let (mut w, work) = with_work_profile();
    let personal = ProfileId::default_profile();
    let shared: Vec<_> = [work.as_str(), "home", "school", "lazy"]
        .into_iter()
        .map(ProfileId::new)
        .collect();
    let independent = ProfileId::new("independent");
    for id in shared.iter().skip(1).chain([&independent]) {
        let mut profile = Profile::new(id.clone(), id.as_str(), ardia_theme::ProfileColor::Plum, 0);
        profile.data_id = Some(personal.to_string());
        profile.share_top_apps = id != &independent;
        Arc::make_mut(&mut w.state.profiles).insert(id.clone(), Arc::new(profile));
        Arc::make_mut(&mut w.state.profile_order).push(id.clone());
    }
    share_top_apps(&mut w);
    let main = w.open();
    let other = w.open();
    for profile in shared.iter().take(3).chain([&independent]) {
        w.act(Action::SwitchProfile {
            window: main.clone(),
            profile: profile.clone(),
        });
    }
    for n in 0..4 {
        pin_tile(&mut w, &main, &format!("https://independent-{n}.example/"));
    }
    let independent_tiles = profile_tiles(&w.state, &main, &independent);
    w.act(Action::SwitchProfile {
        window: main.clone(),
        profile: personal.clone(),
    });
    let source_tiles: Vec<_> = (0..9)
        .map(|n| {
            let page = if n == 4 && missing == 1 { 0 } else { n };
            let tab = w.open_tab(&main, &format!("https://shared-{page}.example/"));
            w.act(Action::SetPin {
                tab: tab.clone(),
                pin: Some(TabPin::TILE),
            });
            tab
        })
        .collect();
    w.act(Action::AddToTileFolder {
        tabs: source_tiles[1..4].to_vec(),
        onto: source_tiles[0].clone(),
        before: None,
    });
    let tabs: Vec<_> = (0..6)
        .map(|n| w.open_tab(&main, &format!("https://sidebar-{n}.example/")))
        .collect();
    let tile_layout = |s: &BrowserState, window: &WindowId, profile: &ProfileId| {
        s.windows[window]
            .tab_ids
            .iter()
            .map(|id| &s.tabs[id])
            .filter(|t| &t.profile_id == profile && t.pin.as_ref().is_some_and(TabPin::is_tile))
            .map(|t| (t.pin_key().to_owned(), t.pin.clone()))
            .collect::<Vec<_>>()
    };
    let expected = tile_layout(&w.state, &other, &personal);
    assert_eq!(expected.len(), 9);
    assert_eq!(
        expected
            .iter()
            .filter(|(_, pin)| pin.as_ref().and_then(TabPin::folder).is_some())
            .count(),
        4
    );
    assert_eq!(w.state.persisted.parked_pins[&shared[3]].tabs.len(), 9);
    for profile in shared.iter().take(3) {
        assert_eq!(tile_layout(&w.state, &main, profile), expected);
    }

    if missing == 2 {
        let absent: Vec<_> = w.state.windows[&other]
            .tab_ids
            .iter()
            .filter(|id| {
                expected[6..]
                    .iter()
                    .any(|(key, _)| w.state.tabs[*id].pin_key() == key)
            })
            .cloned()
            .collect();
        assert_eq!(absent.len(), 3);
        Arc::make_mut(Arc::make_mut(&mut w.state.windows).get_mut(&other).unwrap())
            .tab_ids
            .retain(|id| !absent.contains(id));
        for id in absent {
            Arc::make_mut(&mut w.state.tabs).shift_remove(&id);
        }
    }
    let source_tiles = &source_tiles[..missing];
    let windows = Arc::make_mut(&mut w.state.windows);
    Arc::make_mut(windows.get_mut(&main).unwrap())
        .tab_ids
        .retain(|id| !source_tiles.contains(id));
    let live = Arc::make_mut(&mut w.state.tabs);
    for id in source_tiles {
        live.shift_remove(id);
    }

    let group = w
        .act(Action::GroupTabs {
            tabs,
            name: "Six tabs".into(),
            pinned: true,
        })
        .group
        .unwrap();
    assert!(w.state.groups[&group].pin_key.is_none());
    let check_tiles = |state: &BrowserState| {
        assert_eq!(tile_layout(state, &other, &personal), expected);
        assert_eq!(tile_layout(state, &main, &personal), expected);
        for profile in shared.iter().take(3) {
            assert_eq!(tile_layout(state, &main, profile), expected);
        }
        assert_eq!(profile_tiles(state, &main, &independent), independent_tiles);
    };
    check_tiles(&w.state);
    assert_eq!(w.state.persisted.parked_pins[&shared[3]].tabs.len(), 9);
    w.act(Action::UpdateGroup {
        group,
        patch: ardia_state::GroupPatch {
            name: Some("Renamed".into()),
            ..Default::default()
        },
    });
    check_tiles(&w.state);
    assert!(
        w.state
            .groups
            .values()
            .any(|g| g.window_id == other && g.name == "Renamed")
    );
    w.act(Action::SwitchProfile {
        window: main.clone(),
        profile: shared[3].clone(),
    });
    assert_eq!(tile_layout(&w.state, &main, &shared[3]), expected);
    w.act(Action::SwitchProfile {
        window: main.clone(),
        profile: personal.clone(),
    });
    let tab_with_key = |state: &BrowserState, window: &WindowId, key: &str| {
        state.windows[window]
            .tab_ids
            .iter()
            .find(|id| state.tabs[*id].profile_id == personal && state.tabs[*id].pin_key() == key)
            .cloned()
            .unwrap()
    };
    w.act(Action::FocusWindow {
        window: other.clone(),
    });
    let missing_in_other = [0, 8].map(|i| tab_with_key(&w.state, &other, &expected[i].0));
    Arc::make_mut(Arc::make_mut(&mut w.state.windows).get_mut(&other).unwrap())
        .tab_ids
        .retain(|id| !missing_in_other.contains(id));
    for id in missing_in_other {
        Arc::make_mut(&mut w.state.tabs).shift_remove(&id);
    }
    let remove = tab_with_key(&w.state, &main, &expected[8].0);
    w.act(Action::SetPin {
        tab: remove,
        pin: None,
    });
    assert_eq!(tile_layout(&w.state, &main, &personal), expected[..8]);
    assert_eq!(tile_layout(&w.state, &other, &personal), expected[..8]);
    for profile in &shared {
        assert_eq!(tile_layout(&w.state, &main, profile), expected[..8]);
    }
    let tiles = w.state.windows[&main]
        .tab_ids
        .iter()
        .filter(|id| {
            w.state.tabs[*id].profile_id == personal
                && w.state.tabs[*id].pin.as_ref().is_some_and(TabPin::is_tile)
        })
        .cloned()
        .collect();
    w.act(Action::PinTabs {
        tabs: tiles,
        pin: None,
    });
    for profile in std::iter::once(&personal).chain(&shared) {
        assert!(tile_layout(&w.state, &main, profile).is_empty());
    }
    assert!(tile_layout(&w.state, &other, &personal).is_empty());
    assert_eq!(
        profile_tiles(&w.state, &main, &independent),
        independent_tiles
    );
    check_invariants(&w.state);
}

#[test]
fn only_the_moved_sidebar_rows_can_override_a_stale_pin_type() {
    let a_url = "https://a.example/";
    let b_url = "https://b.example/";
    let mail_url = "https://mail.example/";
    let profile = ProfileId::default_profile();
    for edit in ["group", "move_b", "move_mail", "pin_mail", "drop_rows"] {
        let mut w = World::new();
        let main = w.open();
        let other = w.open();
        let a = w.open_tab(&main, a_url);
        let mail = w.open_tab(&main, mail_url);
        let b = w.open_tab(&main, b_url);
        w.act(Action::PinTabs {
            tabs: vec![a.clone(), mail.clone(), b.clone()],
            pin: Some(TabPin::Row),
        });
        w.act(Action::FocusWindow {
            window: main.clone(),
        });
        let stale = w.state.windows[&other]
            .tab_ids
            .iter()
            .find(|id| w.state.tabs[*id].pin_key() == w.state.tabs[&mail].pin_key())
            .unwrap()
            .clone();
        Arc::make_mut(Arc::make_mut(&mut w.state.tabs).get_mut(&stale).unwrap()).pin =
            Some(TabPin::TILE);
        let action = match edit {
            "group" => Action::GroupTabs {
                tabs: vec![a, b],
                name: "Both".into(),
                pinned: true,
            },
            "move_b" => Action::MoveTabs {
                tabs: vec![b],
                window: main.clone(),
                before: Some(a),
            },
            "drop_rows" => Action::DropPinnedRows {
                tabs: vec![a, mail],
                before: None,
            },
            "pin_mail" => Action::PinTabs {
                tabs: vec![mail],
                pin: Some(TabPin::Row),
            },
            _ => Action::MoveTabs {
                tabs: vec![mail],
                window: main.clone(),
                before: None,
            },
        };
        w.act(action);
        for window in [&main, &other] {
            let tiles = profile_tiles(&w.state, window, &profile);
            let rows: Vec<_> = w.state.windows[window]
                .tab_ids
                .iter()
                .map(|id| &w.state.tabs[id])
                .filter(|tab| tab.pin.as_ref().is_some_and(TabPin::is_row))
                .map(|tab| tab.url.as_str())
                .collect();
            if matches!(edit, "move_mail" | "pin_mail") {
                assert!(tiles.is_empty());
                assert_eq!(rows, [a_url, b_url, mail_url]);
            } else if edit == "drop_rows" {
                assert!(tiles.is_empty());
                assert_eq!(rows, [b_url, a_url, mail_url]);
            } else {
                assert_eq!(tiles, [mail_url], "{edit}");
                if edit == "move_b" {
                    assert_eq!(rows, [b_url, a_url]);
                } else {
                    let group = w
                        .state
                        .groups
                        .values()
                        .find(|g| &g.window_id == window && g.name == "Both")
                        .unwrap();
                    let urls: Vec<_> = group
                        .tab_ids
                        .iter()
                        .map(|t| w.state.tabs[t].url.as_str())
                        .collect();
                    assert_eq!(urls, [a_url, b_url]);
                }
            }
        }
        check_invariants(&w.state);
    }
}

#[test]
fn arranging_a_pinned_group_keeps_members_with_stale_tile_replicas() {
    let mut w = World::new();
    let main = w.open();
    let other = w.open();
    let mail = w.open_tab(&main, "https://mail.example/");
    let wiki = w.open_tab(&main, "https://wiki.example/");
    let group = w
        .act(Action::GroupTabs {
            tabs: vec![mail.clone(), wiki.clone()],
            name: "Both".into(),
            pinned: true,
        })
        .group
        .unwrap();
    w.act(Action::FocusWindow {
        window: main.clone(),
    });
    let copy = w
        .state
        .groups
        .values()
        .find(|g| g.window_id == other && g.name == "Both")
        .unwrap()
        .id
        .clone();
    let stale = w.state.groups[&copy].tab_ids[0].clone();
    Arc::make_mut(Arc::make_mut(&mut w.state.groups).get_mut(&copy).unwrap())
        .tab_ids
        .remove(0);
    Arc::make_mut(Arc::make_mut(&mut w.state.tabs).get_mut(&stale).unwrap()).pin =
        Some(TabPin::TILE);
    w.act(Action::ArrangeTabs {
        window: main.clone(),
        tabs: vec![wiki.clone(), mail.clone()],
        moved: vec![wiki, mail],
    });
    for window in [&main, &other] {
        assert!(profile_tiles(&w.state, window, &ProfileId::default_profile()).is_empty());
    }
    for id in [&group, &copy] {
        let urls: Vec<_> = w.state.groups[id]
            .tab_ids
            .iter()
            .map(|id| w.state.tabs[id].url.as_str())
            .collect();
        assert_eq!(urls, ["https://wiki.example/", "https://mail.example/"]);
    }
}

#[test]
fn unpinning_a_row_removes_only_its_stale_tile_replica() {
    let mut w = World::new();
    let main = w.open();
    let other = w.open();
    let mail = w.open_tab(&main, "https://mail.example/");
    w.act(Action::SetPin {
        tab: mail.clone(),
        pin: Some(TabPin::Row),
    });
    pin_tile(&mut w, &main, "https://docs.example/");
    w.act(Action::ActivateTab { tab: mail.clone() });
    w.act(Action::FocusWindow {
        window: main.clone(),
    });
    let stale = w.state.windows[&other]
        .tab_ids
        .iter()
        .find(|id| w.state.tabs[*id].pin_key() == w.state.tabs[&mail].pin_key())
        .unwrap()
        .clone();
    Arc::make_mut(Arc::make_mut(&mut w.state.tabs).get_mut(&stale).unwrap()).pin =
        Some(TabPin::TILE);

    w.act(Action::SetPin {
        tab: mail.clone(),
        pin: None,
    });

    let profile = ProfileId::default_profile();
    assert_eq!(w.state.windows[&main].active_tab_ids[&profile], mail);
    assert!(w.state.tabs[&mail].pin.is_none());
    for window in [&main, &other] {
        assert_eq!(
            profile_tiles(&w.state, window, &profile),
            ["https://docs.example/"]
        );
        assert!(
            w.state.windows[window]
                .tab_ids
                .iter()
                .all(|id| { !w.state.tabs[id].pin.as_ref().is_some_and(TabPin::is_row) })
        );
    }
    check_invariants(&w.state);
}

#[test]
fn converting_a_row_to_a_tile_keeps_its_metadata_over_stale_tile_copies() {
    let mut w = World::new();
    let main = w.open();
    let other = w.open();
    let row = w.open_tab(&main, "https://mail.example/");
    w.act(Action::SetPin {
        tab: row.clone(),
        pin: Some(TabPin::Row),
    });
    let copies: Vec<_> = [&main, &other]
        .iter()
        .map(|window| {
            w.state.windows[*window]
                .tab_ids
                .iter()
                .find(|id| w.state.tabs[*id].pin.is_some())
                .unwrap()
                .clone()
        })
        .collect();
    let tabs = Arc::make_mut(&mut w.state.tabs);
    Arc::make_mut(tabs.get_mut(&row).unwrap()).custom_title = Some("Current row name".into());
    let stale = Arc::make_mut(tabs.get_mut(&copies[1]).unwrap());
    stale.pin = Some(TabPin::TILE);
    stale.custom_title = Some("Older tile name".into());
    w.act(Action::SetPin {
        tab: row,
        pin: Some(TabPin::TILE),
    });
    for copy in copies {
        assert_eq!(
            w.state.tabs[&copy].custom_title.as_deref(),
            Some("Current row name")
        );
    }
}

#[test]
fn repairing_a_window_does_not_recreate_another_profiles_synced_unpin() {
    let (mut w, work) = with_work_profile();
    let main = w.open();
    let other = w.open();
    let personal = ProfileId::default_profile();
    share_top_apps(&mut w);
    pin_tile(&mut w, &main, "https://mail.example/");
    w.act(Action::SwitchProfile {
        window: main.clone(),
        profile: work.clone(),
    });
    w.act(Action::SwitchProfile {
        window: main.clone(),
        profile: personal.clone(),
    });
    let group_tab = w.open_tab(&main, "https://sidebar.example/");
    let find = |state: &BrowserState, profile: &ProfileId| {
        state.windows[&main]
            .tab_ids
            .iter()
            .find(|id| {
                let tab = &state.tabs[*id];
                &tab.profile_id == profile && tab.pin.as_ref().is_some_and(TabPin::is_tile)
            })
            .unwrap()
            .clone()
    };
    let work_pin = find(&w.state, &work);
    ardia_state::sync_writes::from_sync(|| {
        w.act(Action::SetPin {
            tab: work_pin,
            pin: None,
        })
    });
    assert!(profile_tiles(&w.state, &main, &work).is_empty());
    let missing = find(&w.state, &personal);
    Arc::make_mut(Arc::make_mut(&mut w.state.windows).get_mut(&main).unwrap())
        .tab_ids
        .retain(|id| id != &missing);
    Arc::make_mut(&mut w.state.tabs).shift_remove(&missing);
    w.act(Action::GroupTabs {
        tabs: vec![group_tab],
        name: "Sidebar".into(),
        pinned: true,
    });
    assert_eq!(
        profile_tiles(&w.state, &main, &personal),
        ["https://mail.example/"]
    );
    assert_eq!(
        profile_tiles(&w.state, &other, &personal),
        ["https://mail.example/"]
    );
    assert!(profile_tiles(&w.state, &main, &work).is_empty());
    check_invariants(&w.state);
}
