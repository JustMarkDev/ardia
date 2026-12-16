use crate::common::{T0, World, check_invariants, reloaded};
use ardia_state::actions::{Action, GroupPatch, NewTab};
use ardia_state::ids::{GroupId, ProfileId, TabId, WindowId};
use ardia_state::model::{Orientation, TabPin};
use ardia_state::persistence::session::{LoadOptions, session_from_doc};
use ardia_state::settings::SettingsPatch;
use ardia_state::state::BrowserState;
use ardia_state::windows::WindowKind;
use serde_json::{Map, Value, json};
use std::sync::Arc;

fn open_kind(w: &mut World, kind: WindowKind) -> WindowId {
    w.act(Action::OpenWindow {
        kind,
        profile: None,
        url: None,
        frame: None,
    })
    .window
    .expect("a window")
}

fn group(w: &mut World, tabs: &[&TabId], pinned: bool) -> GroupId {
    w.act(Action::GroupTabs {
        tabs: tabs.iter().map(|t| (*t).clone()).collect(),
        name: "G".into(),
        pinned,
    })
    .group
    .expect("a group")
}

fn create_profile(w: &mut World, name: &str) -> ProfileId {
    w.act(Action::CreateProfile {
        name: name.into(),
        color: None,
        icon: None,
    })
    .profile
    .expect("a profile")
}

fn saved(state: &BrowserState) -> Map<String, Value> {
    match state.to_session_value() {
        Value::Object(doc) => doc,
        other => panic!("session is not an object: {other}"),
    }
}

fn hydrated(doc: Map<String, Value>) -> (BrowserState, usize) {
    let (data, dropped) = session_from_doc(doc, LoadOptions::default());
    let (state, discarded) = BrowserState::hydrate(data, T0);
    (state, dropped + discarded)
}

fn edit_tab(state: &mut BrowserState, tab: &TabId, edit: impl FnOnce(&mut ardia_state::tabs::Tab)) {
    edit(Arc::make_mut(
        Arc::make_mut(&mut state.tabs)
            .get_mut(tab)
            .expect("the tab"),
    ));
}

#[test]
fn an_unknown_or_incognito_default_profile_is_refused() {
    let mut w = World::new();
    w.act(Action::UpdateSettings {
        patch: SettingsPatch::new().set("defaultProfileId", "ghost"),
        from_sync: false,
    });
    w.act(Action::UpdateSettings {
        patch: SettingsPatch::new().set("defaultProfileId", "incognito:w@default"),
        from_sync: true,
    });
    assert_eq!(w.state.settings.default_profile_id, "default");
    let win = w.open();
    assert_eq!(
        w.state.windows[&win].profile_id,
        ProfileId::default_profile()
    );
    check_invariants(&w.state);
    let work = create_profile(&mut w, "Work");
    w.act(Action::UpdateSettings {
        patch: SettingsPatch::new().set("defaultProfileId", work.as_str()),
        from_sync: false,
    });
    assert_eq!(w.state.settings.default_profile_id, work.as_str());
}

#[test]
fn the_last_active_profile_never_names_a_missing_default() {
    let mut state = World::new().state;
    Arc::make_mut(&mut state.settings).default_profile_id = "ghost".into();
    assert_eq!(state.last_active_profile(), ProfileId::default_profile());
}

#[test]
fn an_overflowing_split_resize_keeps_the_split_across_a_reload() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "a.com");
    let b = w.open_tab(&win, "b.com");
    let split = w
        .act(Action::SplitTabs {
            tabs: vec![a, b],
            orientation: Orientation::Horizontal,
        })
        .split
        .expect("a split");
    w.act(Action::ResizeSplit {
        split: split.clone(),
        sizes: vec![f64::MAX, f64::MAX],
    });
    let sizes: Vec<f64> = w.state.splits[&split]
        .slots
        .iter()
        .map(|s| s.size())
        .collect();
    assert_eq!(sizes, vec![0.5, 0.5]);
    assert!(
        w.try_act(Action::ResizeSplit {
            split: split.clone(),
            sizes: vec![1e-308, 1e308],
        })
        .is_err()
    );
    check_invariants(&w.state);
    let back = reloaded(&w.state, T0);
    assert!(back.splits.contains_key(&split));
    check_invariants(&back);
}

#[test]
fn a_profile_row_saved_under_another_key_or_as_incognito_is_dropped() {
    let mut w = World::new();
    w.open();
    let work = create_profile(&mut w, "Work");
    let mut doc = saved(&w.state);
    let profiles = doc
        .get_mut("profiles")
        .and_then(Value::as_object_mut)
        .expect("profiles");
    let mut stray = profiles[work.as_str()].clone();
    stray["id"] = json!("incognito:w@default");
    profiles.insert("incognito:w@default".into(), stray);
    profiles[work.as_str()]["id"] = json!("someone-else");
    let (data, dropped) = session_from_doc(doc, LoadOptions::default());
    assert_eq!(dropped, 2);
    assert!(!data.profiles.contains_key(&work));
    assert!(data.profiles.keys().all(|p| !p.is_incognito()));
}

#[test]
fn a_saved_incognito_tab_in_a_main_window_is_discarded() {
    let mut w = World::new();
    let win = w.open();
    let keep = w.open_tab(&win, "keep.com");
    let leak = w.open_tab(&win, "leak.com");
    let mut doc = saved(&w.state);
    for row in doc["tabs"].as_array_mut().expect("tab rows") {
        if row["id"] == json!(leak.as_str()) {
            row["profileId"] =
                json!(ProfileId::incognito(&win, &ProfileId::default_profile()).as_str());
        }
    }
    let (state, discarded) = hydrated(doc);
    assert!(discarded > 0);
    assert!(state.tabs.contains_key(&keep));
    assert!(!state.tabs.contains_key(&leak));
    check_invariants(&state);
}

#[test]
fn a_saved_group_drops_pinned_and_foreign_profile_tabs() {
    let mut w = World::new();
    let win = w.open();
    let work = create_profile(&mut w, "Work");
    let a = w.open_tab(&win, "a.com");
    let b = w.open_tab(&win, "b.com");
    let c = w.open_tab(&win, "c.com");
    let g = group(&mut w, &[&a, &b, &c], false);
    let mut state = w.state.clone();
    edit_tab(&mut state, &b, |t| {
        t.pin = Some(TabPin::Row);
        t.pinned_url = Some(t.url.clone());
    });
    edit_tab(&mut state, &c, |t| t.profile_id = work.clone());
    let (back, discarded) = hydrated(saved(&state));
    assert!(discarded > 0);
    assert_eq!(back.groups[&g].tab_ids, vec![a]);
    check_invariants(&back);
}

#[test]
fn a_saved_pinned_child_group_and_split_land_in_place_after_a_reload() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "a.com");
    let b = w.open_tab(&win, "b.com");
    let c = w.open_tab(&win, "c.com");
    let x = w.open_tab(&win, "x.com");
    let y = w.open_tab(&win, "y.com");
    let z = w.open_tab(&win, "z.com");
    let parent = group(&mut w, &[&a, &b, &c], true);
    let child = w
        .act(Action::CreateGroup {
            tabs: vec![c.clone()],
            name: "Child".into(),
        })
        .group
        .expect("a child group");
    assert_eq!(w.state.groups[&child].parent_id.as_ref(), Some(&parent));
    w.act(Action::SplitTabs {
        tabs: vec![x, z.clone()],
        orientation: Orientation::Horizontal,
    });
    check_invariants(&w.state);
    let mut state = w.state.clone();
    Arc::make_mut(
        Arc::make_mut(&mut state.groups)
            .get_mut(&parent)
            .expect("parent"),
    )
    .tab_ids
    .retain(|t| *t != c);
    let window = Arc::make_mut(
        Arc::make_mut(&mut state.windows)
            .get_mut(&win)
            .expect("window"),
    );
    window.tab_ids.retain(|t| *t != c && *t != y);
    let z_at = window.tab_ids.iter().position(|t| *t == z).expect("z");
    window.tab_ids.insert(z_at, y.clone());
    window.tab_ids.push(c.clone());
    let (back, _) = hydrated(saved(&state));
    assert!(back.groups[&parent].tab_ids.contains(&c));
    check_invariants(&back);
}

#[test]
fn undo_clear_restores_a_child_group_saved_before_its_parent() {
    let mut w = World::new();
    let win = w.open();
    let keep = w.open_tab(&win, "keep.com");
    w.act(Action::SetPin {
        tab: keep.clone(),
        pin: Some(TabPin::TILE),
    });
    let a = w.open_tab(&win, "a.com");
    let b = w.open_tab(&win, "b.com");
    let c = w.open_tab(&win, "c.com");
    let d = w.open_tab(&win, "d.com");
    let child = group(&mut w, &[&c, &d], false);
    let parent = group(&mut w, &[&a, &b], false);
    w.act(Action::MoveGroup {
        group: child.clone(),
        before: None,
        pinned: false,
        parent: Some(parent.clone()),
    });
    let order: Vec<&GroupId> = w.state.groups.keys().collect();
    assert_eq!(order, vec![&child, &parent]);
    assert_eq!(w.state.groups[&child].parent_id.as_ref(), Some(&parent));
    w.act(Action::ActivateTab { tab: keep });
    w.act(Action::ClearUnpinned {
        window: win.clone(),
    });
    assert!(w.state.groups.is_empty());
    w.act(Action::UndoClear {
        window: win.clone(),
    });
    assert_eq!(w.state.groups[&child].parent_id.as_ref(), Some(&parent));
    assert!(w.state.groups[&parent].tab_ids.contains(&c));
    check_invariants(&w.state);
}

#[test]
fn windows_without_tabs_refuse_tabs_and_peeks() {
    let mut w = World::new();
    let win = w.open();
    let tab = w.open_tab(&win, "a.com");
    w.open_tab(&win, "b.com");
    let work = create_profile(&mut w, "Work");
    let settings = open_kind(&mut w, WindowKind::Settings);
    assert!(
        w.try_act(Action::NewTab {
            window: settings.clone(),
            tab: NewTab::default(),
        })
        .is_err()
    );
    assert!(
        w.try_act(Action::OpenPeek {
            window: settings.clone(),
            url: "https://peek.com".into(),
            source: None,
        })
        .is_err()
    );
    assert!(
        w.try_act(Action::MoveTab {
            tab: tab.clone(),
            window: settings.clone(),
            index: 0,
        })
        .is_err()
    );
    let g = group(&mut w, &[&tab], false);
    assert!(
        w.try_act(Action::MoveGroupToWindow {
            group: g,
            window: settings.clone(),
        })
        .is_err()
    );
    w.act(Action::SwitchProfile {
        window: settings.clone(),
        profile: work.clone(),
    });
    assert_eq!(w.state.windows[&settings].profile_id, work);
    assert!(w.state.windows[&settings].tab_ids.is_empty());
    check_invariants(&w.state);
    w.act(Action::DeleteProfile { profile: work });
    assert_eq!(
        w.state.windows[&settings].profile_id,
        ProfileId::default_profile()
    );
    assert!(w.state.windows[&settings].tab_ids.is_empty());
    check_invariants(&w.state);
}

#[test]
fn incognito_windows_hold_no_pinned_tabs_or_groups() {
    let mut w = World::new();
    w.open();
    let private = open_kind(&mut w, WindowKind::Incognito);
    let pinned = w
        .act(Action::NewTab {
            window: private.clone(),
            tab: NewTab {
                url: Some("a.com".into()),
                pin: Some(TabPin::Row),
                ..NewTab::default()
            },
        })
        .tab
        .expect("a tab");
    assert!(w.state.tabs[&pinned].pin.is_none());
    let b = w.open_tab(&private, "b.com");
    assert!(
        w.try_act(Action::GroupTabs {
            tabs: vec![pinned.clone(), b.clone()],
            name: "G".into(),
            pinned: true,
        })
        .is_err()
    );
    let g = group(&mut w, &[&pinned, &b], false);
    assert!(
        w.try_act(Action::UpdateGroup {
            group: g.clone(),
            patch: GroupPatch {
                pinned: Some(true),
                ..GroupPatch::default()
            },
        })
        .is_err()
    );
    assert!(
        w.try_act(Action::MoveGroup {
            group: g.clone(),
            before: None,
            pinned: true,
            parent: None,
        })
        .is_err()
    );
    assert!(!w.state.groups[&g].pinned);
    check_invariants(&w.state);
}

#[test]
fn dropping_a_tab_from_another_window_into_a_group_keeps_its_pin() {
    let mut w = World::new();
    let here = w.open();
    let a = w.open_tab(&here, "a.com");
    let b = w.open_tab(&here, "b.com");
    let g = group(&mut w, &[&a, &b], false);
    let there = w.open();
    w.open_tab(&there, "keep.com");
    let row = w.open_tab(&there, "row.com");
    w.act(Action::SetPin {
        tab: row.clone(),
        pin: Some(TabPin::Row),
    });
    w.act(Action::DropIntoGroup {
        group: g.clone(),
        tabs: vec![row.clone()],
    });
    assert_eq!(w.state.tabs[&row].pin, Some(TabPin::Row));
    assert_eq!(w.state.groups[&g].tab_ids, vec![a, b]);
    check_invariants(&w.state);
}
