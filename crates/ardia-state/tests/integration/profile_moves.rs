use crate::common;
use crate::common::{World, check_invariants};
use ardia_state::actions::{Action, GroupPlace};
use ardia_state::groups;
use ardia_state::model::Orientation;

#[test]
fn a_tab_moved_to_another_profile_keeps_its_page_and_lands_in_that_profile() {
    let mut w = World::new();
    let win = w.open();
    let tab = w.open_tab(&win, "https://a.test/");
    let home = w.default_profile();
    let work = w
        .act(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .profile
        .expect("a profile");
    w.act(Action::MoveTabsToProfile {
        tabs: vec![tab.clone()],
        profile: work.clone(),
        before: None,
        background: false,
    });
    assert_eq!(w.state.tabs[&tab].profile_id, work, "the tab keeps its id");
    let moved = w
        .state
        .tabs
        .values()
        .filter(|t| t.profile_id == work && t.url == "https://a.test/")
        .count();
    assert_eq!(moved, 1);
    assert_eq!(w.state.windows[&win].profile_id, work);
    assert!(
        !w.state
            .tabs
            .values()
            .any(|t| t.profile_id == home && t.url == "https://a.test/")
    );
    check_invariants(&w.state);
}

#[test]
fn moving_into_the_same_profile_changes_nothing() {
    let mut w = World::new();
    let win = w.open();
    let tab = w.open_tab(&win, "https://a.test/");
    let home = w.default_profile();
    w.act(Action::MoveTabsToProfile {
        tabs: vec![tab.clone()],
        profile: home,
        before: None,
        background: false,
    });
    assert!(w.state.tabs.contains_key(&tab));
}

fn work_profile(w: &mut World) -> ardia_state::ProfileId {
    w.act(Action::CreateProfile {
        name: "Work".into(),
        color: None,
        icon: None,
    })
    .profile
    .expect("a profile")
}

#[test]
fn a_moved_tab_keeps_its_place_creation_time_and_custom_title() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "https://a.test/");
    let b = w.open_tab(&win, "https://b.test/");
    let c = w.open_tab(&win, "https://c.test/");
    w.act(Action::RenameTab {
        tab: b.clone(),
        title: Some("Bee".into()),
    });
    let created = w.state.tabs[&b].created_at;
    let work = work_profile(&mut w);
    let out = w.act(Action::MoveTabsToProfile {
        tabs: vec![b.clone()],
        profile: work.clone(),
        before: None,
        background: true,
    });
    assert_eq!(out.tab.as_ref(), Some(&b));
    let moved = &w.state.tabs[&b];
    assert_eq!(moved.profile_id, work);
    assert_eq!(moved.created_at, created);
    assert_eq!(moved.custom_title.as_deref(), Some("Bee"));
    assert!(moved.page.has_page());
    assert!(moved.live.engine_tab_id.is_none());
    let order = w.order(&win);
    assert!(order.contains(&a) && order.contains(&b) && order.contains(&c));
    check_invariants(&w.state);
}

#[test]
fn a_group_holding_groups_moves_with_its_tabs_nesting_and_split() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "https://a.test/");
    let b = w.open_tab(&win, "https://b.test/");
    let c = w.open_tab(&win, "https://c.test/");
    let d = w.open_tab(&win, "https://d.test/");
    let home = w.default_profile();
    let outer = w
        .act(Action::GroupTabs {
            tabs: vec![a.clone(), b.clone()],
            name: "Outer".into(),
            pinned: false,
        })
        .group
        .expect("outer");
    let inner = w
        .act(Action::GroupTabs {
            tabs: vec![c.clone(), d.clone()],
            name: "Inner".into(),
            pinned: false,
        })
        .group
        .expect("inner");
    w.act(Action::MoveGroup {
        group: inner.clone(),
        before: None,
        pinned: false,
        parent: Some(outer.clone()),
    });
    assert_eq!(
        w.state.groups[&inner].parent_id.as_ref(),
        Some(&outer),
        "the inner group nests"
    );
    w.act(Action::SplitTabs {
        tabs: vec![c.clone(), d.clone()],
        orientation: Orientation::Horizontal,
    });
    assert!(w.state.split_of(c.as_str()).is_some());
    let work = work_profile(&mut w);
    w.act(Action::SwitchProfile {
        window: win.clone(),
        profile: home,
    });
    let out = w.act(Action::MoveGroupToProfile {
        group: outer.clone(),
        profile: work.clone(),
        background: true,
        place: None,
    });
    let root = out.group.expect("the moved group");
    for t in [&a, &b, &c, &d] {
        assert_eq!(w.state.tabs[t].profile_id, work, "{t} keeps its id");
    }
    assert!(!w.state.groups.contains_key(&outer));
    let moved = &w.state.groups[&root];
    assert_eq!(moved.profile_id, work);
    assert_eq!(moved.name, "Outer");
    assert!(moved.parent_id.is_none());
    for t in [&a, &b, &c, &d] {
        assert!(moved.tab_ids.contains(t));
    }
    let child = groups::descendants(&w.state.groups, root.as_str());
    assert_eq!(child.len(), 1, "the inner group moves inside it");
    let child = &w.state.groups[&child[0]];
    assert_eq!(child.name, "Inner");
    assert_eq!(child.profile_id, work);
    assert_eq!(child.tab_ids, vec![c.clone(), d.clone()]);
    let split = w.state.split_of(c.as_str()).expect("the split comes back");
    assert!(split.tab_ids().contains(&d));
    check_invariants(&w.state);
}

fn profile_order(
    w: &World,
    win: &ardia_state::WindowId,
    profile: &ardia_state::ProfileId,
) -> Vec<ardia_state::TabId> {
    w.order(win)
        .into_iter()
        .filter(|t| &w.state.tabs[t].profile_id == profile)
        .collect()
}

#[test]
fn a_group_moved_to_another_profile_lands_in_the_slot_and_lane_it_was_dropped_on() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "https://a.test/");
    let b = w.open_tab(&win, "https://b.test/");
    let c = w.open_tab(&win, "https://c.test/");
    let d = w.open_tab(&win, "https://d.test/");
    let home = w.default_profile();
    let listed = w
        .act(Action::GroupTabs {
            tabs: vec![a.clone(), b.clone()],
            name: "Listed".into(),
            pinned: false,
        })
        .group
        .expect("listed");
    let pinned = w
        .act(Action::GroupTabs {
            tabs: vec![c.clone(), d.clone()],
            name: "Pinned".into(),
            pinned: true,
        })
        .group
        .expect("pinned");
    let work = work_profile(&mut w);
    w.act(Action::SwitchProfile {
        window: win.clone(),
        profile: work.clone(),
    });
    let w1 = w.open_tab(&win, "https://w1.test/");
    let w2 = w.open_tab(&win, "https://w2.test/");
    let w3 = w.open_tab(&win, "https://w3.test/");
    w.act(Action::SwitchProfile {
        window: win.clone(),
        profile: home,
    });
    let listed = w
        .act(Action::MoveGroupToProfile {
            group: listed,
            profile: work.clone(),
            background: true,
            place: Some(GroupPlace {
                before: Some(w3),
                pinned: true,
                parent: None,
            }),
        })
        .group
        .expect("the moved group");
    assert!(
        w.state.groups[&listed].pinned,
        "an unpinned group dropped in the pinned lane pins"
    );
    let order = profile_order(&w, &win, &work);
    let at = order.iter().position(|t| *t == a).expect("a moved");
    assert_eq!(order[at..at + 2], [a, b]);
    let pinned = w
        .act(Action::MoveGroupToProfile {
            group: pinned,
            profile: work.clone(),
            background: true,
            place: Some(GroupPlace {
                before: Some(w2.clone()),
                pinned: false,
                parent: None,
            }),
        })
        .group
        .expect("the moved group");
    assert!(
        !w.state.groups[&pinned].pinned,
        "a pinned group dropped in the list unpins"
    );
    let order = profile_order(&w, &win, &work);
    let at = order.iter().position(|t| *t == w1).expect("w1");
    assert_eq!(
        order[at..at + 4],
        [w1, c, d, w2],
        "the pinned group lands between w1 and w2: {order:?}"
    );
    check_invariants(&w.state);
}

#[test]
fn dropping_a_tab_on_an_unvisited_profile_brings_back_its_parked_pins() {
    let mut w = World::new();
    let work = work_profile(&mut w);
    let personal = w.default_profile();
    let first = w.open();
    w.act(Action::SwitchProfile {
        window: first.clone(),
        profile: work.clone(),
    });
    let pinned = w.open_tab(&first, "https://pinned.work/");
    w.act(Action::SetPin {
        tab: pinned,
        pin: Some(ardia_state::model::TabPin::Row),
    });
    w.act(Action::SwitchProfile {
        window: first.clone(),
        profile: personal,
    });
    let second = w.open();
    w.act(Action::CloseWindow { window: first });
    assert!(
        w.state.persisted.parked_pins.contains_key(&work),
        "the work pins are parked"
    );
    let dragged = w.open_tab(&second, "https://dragged.com/");
    w.act(Action::MoveTabsToProfile {
        tabs: vec![dragged.clone()],
        profile: work.clone(),
        before: None,
        background: false,
    });
    assert_eq!(w.state.tabs[&dragged].profile_id, work);
    assert!(!w.state.persisted.parked_pins.contains_key(&work));
    let pins: Vec<String> = w.state.windows[&second]
        .tab_ids
        .iter()
        .map(|t| &w.state.tabs[t])
        .filter(|t| t.profile_id == work && t.pin.is_some())
        .map(|t| t.url.clone())
        .collect();
    assert_eq!(pins, ["https://pinned.work/"]);
    check_invariants(&w.state);
}

struct Spaces {
    w: World,
    win: ardia_state::WindowId,
    work: ardia_state::ProfileId,
    ids: std::collections::HashMap<&'static str, ardia_state::TabId>,
}

fn spaces() -> Spaces {
    let mut w = World::new();
    let work = work_profile(&mut w);
    let home = w.default_profile();
    let win = w.open();
    let mut ids = std::collections::HashMap::new();
    for h in ["a", "b", "c", "d"] {
        ids.insert(h, w.open_tab(&win, &format!("https://{h}.test/")));
    }
    w.act(Action::SwitchProfile {
        window: win.clone(),
        profile: work.clone(),
    });
    for h in ["x", "y", "z"] {
        ids.insert(h, w.open_tab(&win, &format!("https://{h}.test/")));
    }
    w.act(Action::SwitchProfile {
        window: win.clone(),
        profile: home,
    });
    Spaces { w, win, work, ids }
}

fn hosts(w: &World, win: &ardia_state::WindowId, profile: &ardia_state::ProfileId) -> Vec<String> {
    w.state
        .view_tabs(win.as_str(), Some(profile))
        .iter()
        .filter_map(|t| {
            t.url
                .strip_prefix("https://")
                .and_then(|u| u.strip_suffix(".test/"))
                .map(str::to_owned)
        })
        .collect()
}

#[test]
fn an_end_drop_into_another_profiles_list_lands_after_its_tabs() {
    let Spaces {
        mut w,
        win,
        work,
        ids,
    } = spaces();
    w.act(Action::DropTabsInProfile {
        tabs: vec![ids["b"].clone()],
        profile: work.clone(),
        before: None,
        lane: ardia_state::actions::ProfileLane::List(None),
    });
    assert_eq!(hosts(&w, &win, &work), ["x", "y", "z", "b"]);
    w.act(Action::DropTabsInProfile {
        tabs: vec![ids["x"].clone()],
        profile: work.clone(),
        before: None,
        lane: ardia_state::actions::ProfileLane::List(None),
    });
    assert_eq!(hosts(&w, &win, &work), ["y", "z", "b", "x"]);
    assert_eq!(w.active(&win), ids["x"]);
    check_invariants(&w.state);
}

#[test]
fn an_end_drop_on_another_profiles_group_header_joins_the_group_last() {
    let Spaces {
        mut w,
        win,
        work,
        ids,
    } = spaces();
    let group = w
        .act(Action::GroupTabs {
            tabs: vec![ids["x"].clone(), ids["y"].clone()],
            name: "W".into(),
            pinned: false,
        })
        .group
        .expect("a group");
    w.act(Action::UpdateGroup {
        group: group.clone(),
        patch: ardia_state::actions::GroupPatch {
            collapsed: Some(true),
            ..Default::default()
        },
    });
    w.act(Action::DropTabsInProfile {
        tabs: vec![ids["a"].clone()],
        profile: work.clone(),
        before: None,
        lane: ardia_state::actions::ProfileLane::List(Some(group.clone())),
    });
    assert_eq!(w.state.tabs[&ids["a"]].profile_id, work);
    assert_eq!(
        w.state.groups[&group].tab_ids,
        [ids["x"].clone(), ids["y"].clone(), ids["a"].clone()]
    );
    assert_eq!(hosts(&w, &win, &work), ["x", "y", "a", "z"]);
    check_invariants(&w.state);
}

#[test]
fn an_end_drop_into_another_profiles_pinned_rows_lands_after_its_rows() {
    let Spaces {
        mut w,
        win,
        work,
        ids,
    } = spaces();
    w.act(Action::SetPin {
        tab: ids["x"].clone(),
        pin: Some(ardia_state::model::TabPin::Row),
    });
    w.act(Action::SetPin {
        tab: ids["y"].clone(),
        pin: Some(ardia_state::model::TabPin::Row),
    });
    w.act(Action::DropTabsInProfile {
        tabs: vec![ids["c"].clone()],
        profile: work.clone(),
        before: None,
        lane: ardia_state::actions::ProfileLane::Row,
    });
    assert_eq!(hosts(&w, &win, &work), ["x", "y", "c", "z"]);
    assert!(
        w.state.tabs[&ids["c"]]
            .pin
            .as_ref()
            .is_some_and(ardia_state::model::TabPin::is_row)
    );
    check_invariants(&w.state);
}

fn sharing_spaces() -> (World, ardia_state::WindowId, ardia_state::ProfileId) {
    let mut s = World::new().state;
    let work = ardia_state::ProfileId::new("work");
    let mut p = ardia_state::profiles::Profile::new(
        work.clone(),
        "Work",
        ardia_theme::ProfileColor::Plum,
        0,
    );
    p.share_top_apps = true;
    p.data_id = Some(ardia_state::ProfileId::default_profile().to_string());
    std::sync::Arc::make_mut(&mut s.profiles).insert(work.clone(), std::sync::Arc::new(p));
    std::sync::Arc::make_mut(&mut s.profile_order).push(work.clone());
    let mut w = World::from_state(s);
    w.act(Action::UpdateProfile {
        profile: ardia_state::ProfileId::default_profile(),
        patch: ardia_state::actions::ProfilePatch {
            share_top_apps: Some(true),
            ..Default::default()
        },
    });
    let win = w.open();
    (w, win, work)
}

fn mail_tiles(
    w: &World,
    win: &ardia_state::WindowId,
    profile: &ardia_state::ProfileId,
) -> Vec<ardia_state::TabId> {
    w.state
        .view_tabs(win.as_str(), Some(profile))
        .iter()
        .filter(|t| {
            t.pin
                .as_ref()
                .is_some_and(ardia_state::model::TabPin::is_tile)
                && t.pinned_url.as_deref().unwrap_or(&t.url) == "https://mail.test/"
        })
        .map(|t| t.id.clone())
        .collect()
}

#[test]
fn a_shared_top_app_dropped_in_another_profile_takes_that_profiles_copy() {
    let (mut w, win, work) = sharing_spaces();
    let home = w.default_profile();
    let first_mail = w.open_tab(&win, "https://mail.test/");
    w.open_tab(&win, "https://a.test/");
    w.act(Action::SetPin {
        tab: first_mail,
        pin: Some(ardia_state::model::TabPin::TILE),
    });
    w.act(Action::SwitchProfile {
        window: win.clone(),
        profile: work.clone(),
    });
    w.act(Action::SwitchProfile {
        window: win.clone(),
        profile: home.clone(),
    });
    let copies = mail_tiles(&w, &win, &work);
    assert_eq!(copies.len(), 1, "the work profile has its own copy");
    let copy = copies[0].clone();
    let mail = mail_tiles(&w, &win, &home)[0].clone();
    assert_ne!(copy, mail);
    w.act(Action::DropTabsInProfile {
        tabs: vec![mail.clone()],
        profile: work.clone(),
        before: None,
        lane: ardia_state::actions::ProfileLane::Tile,
    });
    assert_eq!(
        w.state.tabs[&mail].profile_id, home,
        "the dragged tile stays home"
    );
    assert_eq!(mail_tiles(&w, &win, &work), std::slice::from_ref(&copy));
    assert_eq!(mail_tiles(&w, &win, &home), std::slice::from_ref(&mail));
    assert_eq!(w.active(&win), copy);
    check_invariants(&w.state);
}

#[test]
fn a_shared_top_app_dropped_in_another_profiles_rows_turns_its_copy_into_a_row() {
    let (mut w, win, work) = sharing_spaces();
    let home = w.default_profile();
    let first_mail = w.open_tab(&win, "https://mail.test/");
    w.open_tab(&win, "https://a.test/");
    w.act(Action::SetPin {
        tab: first_mail,
        pin: Some(ardia_state::model::TabPin::TILE),
    });
    w.act(Action::SwitchProfile {
        window: win.clone(),
        profile: work.clone(),
    });
    w.act(Action::SwitchProfile {
        window: win.clone(),
        profile: home.clone(),
    });
    let copy = mail_tiles(&w, &win, &work)[0].clone();
    let mail = mail_tiles(&w, &win, &home)[0].clone();
    w.act(Action::DropTabsInProfile {
        tabs: vec![mail.clone()],
        profile: work.clone(),
        before: None,
        lane: ardia_state::actions::ProfileLane::Row,
    });
    assert!(
        w.state.tabs.get(&mail).is_none_or(|t| t.profile_id == home),
        "the dragged tile never moves into the other profile"
    );
    let work_mail = w
        .state
        .view_tabs(win.as_str(), Some(&work))
        .iter()
        .filter(|t| t.pinned_url.as_deref().unwrap_or(&t.url) == "https://mail.test/")
        .count();
    assert_eq!(work_mail, 1, "the work profile keeps one mail tab");
    assert!(
        w.state.tabs[&copy]
            .pin
            .as_ref()
            .is_some_and(ardia_state::model::TabPin::is_row),
        "the copy became a pinned row"
    );
    assert_eq!(w.active(&win), copy);
    check_invariants(&w.state);
}

fn hydrated_with(w: &World, key: &str, order: serde_json::Value) -> (World, usize) {
    let mut doc = match w.state.to_session_value() {
        serde_json::Value::Object(doc) => doc,
        other => panic!("session is not an object: {other}"),
    };
    doc.insert(key.into(), order);
    let (data, dropped) = ardia_state::persistence::session::session_from_doc(
        doc,
        ardia_state::persistence::session::LoadOptions::default(),
    );
    let (state, repaired) = ardia_state::state::BrowserState::hydrate(data, common::T0);
    (World::from_state(state), dropped + repaired)
}

fn hydrated_with_order(w: &World, order: serde_json::Value) -> World {
    hydrated_with(w, "profileOrder", order).0
}

#[test]
fn repeated_and_unknown_ids_in_saved_orders_are_counted_as_repairs() {
    let mut w = World::new();
    let first = w.open();
    let second = w.open();
    let home = w.default_profile();
    let (_, repaired) = hydrated_with(
        &w,
        "profileOrder",
        serde_json::json!([home.as_str(), "gone", home.as_str(), home.as_str()]),
    );
    assert_eq!(repaired, 3);
    let (loaded, repaired) = hydrated_with(
        &w,
        "windowOrder",
        serde_json::json!([
            first.as_str(),
            second.as_str(),
            first.as_str(),
            "gone-window",
            second.as_str()
        ]),
    );
    assert_eq!(repaired, 3, "two repeats and one id with no window");
    assert_eq!(loaded.state.window_order.as_slice(), &[first, second]);
    assert_eq!(loaded.state.focus_order.len(), 2);
    check_invariants(&loaded.state);
}

#[test]
fn a_saved_profile_order_with_repeats_loads_each_profile_once_and_keeps_the_last_one() {
    let mut w = World::new();
    w.open();
    let home = w.default_profile();
    let mut w = hydrated_with_order(
        &w,
        serde_json::json!([home.as_str(), "gone", home.as_str(), home.as_str()]),
    );
    assert_eq!(
        w.state.profile_order.as_slice(),
        std::slice::from_ref(&home)
    );
    check_invariants(&w.state);
    let refused = w.try_act(Action::DeleteProfile {
        profile: home.clone(),
    });
    assert!(refused.is_err(), "the only profile can't be deleted");
    assert!(w.state.profiles.contains_key(&home));
}

#[test]
fn repeats_in_a_saved_profile_order_keep_the_first_position() {
    let mut w = World::new();
    w.open();
    let home = w.default_profile();
    let work = w
        .act(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .profile
        .expect("a profile");
    let mut w = hydrated_with_order(
        &w,
        serde_json::json!([work.as_str(), home.as_str(), work.as_str()]),
    );
    assert_eq!(
        w.state.profile_order.as_slice(),
        &[work.clone(), home.clone()]
    );
    check_invariants(&w.state);
    w.act(Action::DeleteProfile { profile: work });
    assert_eq!(
        w.state.profile_order.as_slice(),
        std::slice::from_ref(&home)
    );
    let refused = w.try_act(Action::DeleteProfile { profile: home });
    assert!(refused.is_err());
    check_invariants(&w.state);
}

#[test]
fn deleting_the_only_profile_is_refused_even_when_the_order_repeats_it() {
    let mut w = World::new();
    w.open();
    let home = w.default_profile();
    w.state.profile_order = std::sync::Arc::new(vec![home.clone(), home.clone()]);
    let refused = w.try_act(Action::DeleteProfile {
        profile: home.clone(),
    });
    assert!(refused.is_err(), "the only profile can't be deleted");
    assert!(w.state.profiles.contains_key(&home));
}
