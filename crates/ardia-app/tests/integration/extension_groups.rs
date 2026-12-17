use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_app::CoordinatorConfig;
use ardia_app::control_scope::ControlScope;
use ardia_engine::{
    BrowserEngine, EngineError, MockBrowserEngine, abi::decode_service_event, mock::MockCall,
};
use ardia_state::{Action, TabId};
use parking_lot::Mutex;
use serde_json::{Value, json};

use crate::common::{Harness, fresh_store};

fn strip(h: &Harness, tabs: &[(i32, Option<&str>)], groups: Value) {
    let tabs: Vec<_> = tabs
        .iter()
        .map(|(tab, group)| json!({"tab": tab, "pinned": false, "group": group}))
        .collect();
    let payload = json!({
        "profile": "/profiles/Default", "window": 37, "tabs": tabs, "groups": groups
    });
    h.engine
        .emit(decode_service_event("tabs.strip", &payload.to_string()));
    h.pump();
}

fn session(h: &Harness, id: &TabId) -> i32 {
    h.engine.tab_info(h.live(id)).unwrap().tab_id
}

fn agents() -> Value {
    json!([{"id": "token", "title": "Agents", "color": "blue", "collapsed": true}])
}

#[test]
fn extension_groups_reach_both_control_apis_and_follow_the_strip() {
    let _scope = ControlScope::isolated();
    let h = Harness::new("groups");
    let anchor = h.open_active("https://anchor.example/");
    let window = h.app.engine_window(&h.window()).unwrap();
    let profile = h.app.engine_profile(&h.profile()).unwrap();
    let page = h
        .engine
        .simulate_extension_tab(window, profile, "https://example.com/")
        .unwrap();
    let a = session(&h, &anchor);
    let b = h.engine.tab_info(page).unwrap().tab_id;
    let token = Some("token");
    let groups = || h.app.answer_control("tabGroups.list", &json!({})).unwrap();
    strip(&h, &[(a, None), (b, token)], agents());
    let listed = groups();
    assert_eq!(listed["total"], 1);
    let group = &listed["items"][0];
    assert_eq!(group["title"], "Agents");
    assert_eq!(group["color"], "blue");
    assert_eq!(group["collapsed"], true);
    let tabs = h.app.answer_control("tabs.list", &json!({})).unwrap();
    let tab = tabs
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["url"] == "https://example.com/")
        .unwrap();
    assert_eq!(tab["group"], group["id"]);
    assert_eq!(group["tabIds"], json!([tab["id"]]));
    assert_eq!(h.active(&h.window()), anchor);
    assert!(
        h.engine
            .calls()
            .iter()
            .any(|c| matches!(c, MockCall::Service { name, profile_dir, .. } if name == "ac_tabs_watch" && profile_dir.ends_with("/Default")))
    );

    strip(&h, &[(b, token), (a, None)], agents());
    let state = h.state();
    let order = &state.window(h.window().as_str()).unwrap().tab_ids;
    assert!(
        order.iter().position(|t| t.as_str() == tab["id"]).unwrap()
            < order.iter().position(|t| t == &anchor).unwrap()
    );
    let renamed = json!([{"id":"token", "title":"Done", "color":"red", "collapsed":false}]);
    strip(&h, &[(b, token), (a, token)], renamed.clone());
    let runs = h.app.reconcile_runs();
    strip(&h, &[(b, token), (a, token)], renamed.clone());
    assert_eq!(h.app.reconcile_runs(), runs);
    let after = groups();
    assert_eq!(after["total"], 1);
    let updated = &after["items"][0];
    assert_eq!(updated["id"], group["id"]);
    assert_eq!(updated["title"], "Done");
    assert_eq!(updated["color"], "red");
    assert_eq!(updated["collapsed"], false);
    assert_eq!(updated["tabIds"], json!([tab["id"], anchor]));
    strip(&h, &[(b, None), (a, token)], renamed);
    assert_eq!(groups()["items"][0]["tabIds"], json!([anchor]));
    strip(&h, &[(b, None), (a, None)], json!([]));
    assert_eq!(groups()["total"], 0);
}

#[test]
fn extension_groups_leave_native_and_pinned_tabs_alone() {
    let _scope = ControlScope::isolated();
    let h = Harness::new("native");
    let regular = h.open_active("https://regular.example/");
    let pinned = h.open_active("https://pinned.example/");
    let page = h.open_active("https://page.example/");
    let a = session(&h, &regular);
    let b = session(&h, &pinned);
    let c = session(&h, &page);
    h.act(Action::SetPin {
        tab: pinned.clone(),
        pin: Some(ardia_state::model::TabPin::TILE),
    });
    let native = h
        .act(Action::CreateGroup {
            tabs: vec![regular.clone()],
            name: "Agents".into(),
        })
        .group
        .unwrap();
    strip(
        &h,
        &[(a, None), (b, Some("token")), (c, Some("token"))],
        agents(),
    );
    assert_eq!(h.state().groups.len(), 2);
    assert!(h.state().group_of(pinned.as_str()).is_none());
    h.act(Action::CloseTabs {
        tabs: vec![page],
        last_closes_window: false,
    });
    strip(&h, &[(a, None), (c, Some("token"))], agents());
    assert_eq!(h.state().groups.len(), 1);
    assert_eq!(h.state().group_of(regular.as_str()).unwrap().id, native);
}

#[test]
fn extension_groups_use_the_latest_snapshot_when_a_tab_finishes_opening() {
    let _scope = ControlScope::isolated();
    let h = Harness::new("pending");
    let anchor = h.open_active("https://anchor.example/");
    let a = session(&h, &anchor);
    h.engine.defer_tab_opens(true);
    let page = h.open_active("https://pending.example/");
    let opening = h.live(&page);
    assert_eq!(session(&h, &page), 0);
    let b = a + 1;
    strip(&h, &[(a, None), (b, Some("token"))], agents());
    assert!(h.state().groups.is_empty());
    let updated = json!([{"id":"token", "title":"Ready", "color":"orange", "collapsed":false}]);
    strip(&h, &[(a, None), (b, Some("token"))], updated);
    h.engine.finish_tab_open(opening);
    h.pump();
    assert_eq!(session(&h, &page), b);
    let state = h.state();
    let group = state
        .group_of(page.as_str())
        .expect("the pending tab joined");
    assert_eq!(group.name, "Ready");
    assert_eq!(group.tab_ids, vec![page.clone()]);
    for (profile, private) in [("Profile Other", false), ("Default", true)] {
        let payload = json!({
            "profile": profile, "window": 37, "offTheRecord": private,
            "tabs": [{"tab":a,"group":"token","pinned":false}], "groups":agents()
        });
        h.engine
            .emit(decode_service_event("tabs.strip", &payload.to_string()));
        h.pump();
        assert!(h.state().group_of(anchor.as_str()).is_none());
        assert_eq!(h.state().group_of(page.as_str()).unwrap().id, group.id);
    }
}

#[test]
fn extension_groups_transfer_tabs_by_token_without_resetting_native_edits() {
    let _scope = ControlScope::isolated();
    let h = Harness::new("transfer");
    let one = h.open_active("https://one.example/");
    let two = h.open_active("https://two.example/");
    let a = session(&h, &one);
    let b = session(&h, &two);
    let mut groups = agents();
    let mut other = groups[0].clone();
    other["id"] = json!("other");
    groups.as_array_mut().unwrap().push(other.clone());
    strip(&h, &[(a, Some("token")), (b, Some("other"))], groups);
    let state = h.state();
    assert_eq!(state.groups.len(), 2);
    let target = state.group_of(two.as_str()).unwrap().id.clone();
    h.act(Action::UpdateGroup {
        group: target.clone(),
        patch: ardia_state::GroupPatch {
            collapsed: Some(false),
            ..Default::default()
        },
    });
    other["title"] = json!("Updated");
    strip(
        &h,
        &[(b, Some("other")), (a, Some("other"))],
        json!([other]),
    );
    let state = h.state();
    assert_eq!(state.groups.len(), 1);
    let group = state.groups.get(&target).unwrap();
    assert_eq!(group.tab_ids, vec![two, one]);
    assert!(!group.collapsed);
    assert_eq!(group.name, "Updated");
}

#[test]
fn extension_groups_reuse_restored_tokens_and_keep_unrelated_tabs_in_place() {
    let _scope = ControlScope::isolated();
    let h = Harness::new("restored");
    let one = h.open_active("https://one.example/");
    let two = h.open_active("https://two.example/");
    let order = h
        .state()
        .window(h.window().as_str())
        .unwrap()
        .tab_ids
        .clone();
    let first = order.iter().find(|t| **t == one || **t == two).unwrap();
    let restored = h
        .act(Action::CreateGroup {
            tabs: vec![first.clone()],
            name: "Saved".into(),
        })
        .group
        .unwrap();
    h.act(Action::UpdateGroup {
        group: restored.clone(),
        patch: ardia_state::GroupPatch {
            chromium_group_id: Some("token".into()),
            ..Default::default()
        },
    });
    strip(&h, &[(session(&h, first), Some("token"))], agents());
    let state = h.state();
    assert_eq!(state.groups.len(), 1);
    assert_eq!(state.groups[&restored].name, "Agents");
    assert_eq!(state.window(h.window().as_str()).unwrap().tab_ids, order);
}

fn watch_calls(h: &Harness) -> usize {
    h.engine
        .calls()
        .iter()
        .filter(|c| matches!(c, MockCall::Service { name, .. } if name == "ac_tabs_watch"))
        .count()
}

#[test]
fn a_failed_strip_watch_retries_until_the_engine_answers_but_never_for_a_missing_service() {
    let _scope = ControlScope::isolated();
    let now = Arc::new(Mutex::new(Instant::now()));
    let failures = Arc::new(Mutex::new(2_usize));
    let reading = Arc::clone(&now);
    let left = Arc::clone(&failures);
    let h = Harness::prepared(
        fresh_store("retry"),
        MockBrowserEngine::started(),
        CoordinatorConfig::default(),
        move |h| {
            h.app.set_clock(move || *reading.lock());
            h.engine.set_service_handler("ac_tabs_watch", move |_, _| {
                let mut left = left.lock();
                if *left == 0 {
                    return Ok(json!({}));
                }
                *left -= 1;
                Err(EngineError::Failed("busy".into()))
            });
        },
    );
    let advance = |by: Duration| {
        *now.lock() += by;
        let reading = Arc::clone(&now);
        h.app.set_clock(move || *reading.lock());
        h.pump();
    };
    assert_eq!(watch_calls(&h), 1);
    advance(Duration::from_secs(1));
    assert_eq!(watch_calls(&h), 2);
    advance(Duration::from_secs(4));
    assert_eq!(watch_calls(&h), 3);
    assert_eq!(*failures.lock(), 0);
    advance(Duration::from_secs(60));
    assert_eq!(watch_calls(&h), 3);

    let missing = Harness::new("missing");
    let held = Arc::new(Mutex::new(Instant::now()));
    let reading = Arc::clone(&held);
    missing.app.set_clock(move || *reading.lock());
    assert_eq!(watch_calls(&missing), 1);
    *held.lock() += Duration::from_secs(60);
    let reading = Arc::clone(&held);
    missing.app.set_clock(move || *reading.lock());
    missing.pump();
    assert_eq!(watch_calls(&missing), 1);
}

#[test]
fn a_tab_held_by_a_local_group_joins_the_extension_group_once_it_leaves() {
    let _scope = ControlScope::isolated();
    let h = Harness::new("held");
    let one = h.open_active("https://one.example/");
    let two = h.open_active("https://two.example/");
    let a = session(&h, &one);
    let b = session(&h, &two);
    let local = h
        .act(Action::CreateGroup {
            tabs: vec![one.clone()],
            name: "Mine".into(),
        })
        .group
        .unwrap();
    let both = [(a, Some("token")), (b, Some("token"))];
    strip(&h, &both, agents());
    assert_eq!(h.state().group_of(one.as_str()).unwrap().id, local);
    let mirrored = h.state().group_of(two.as_str()).unwrap().id.clone();
    assert_ne!(mirrored, local);
    h.act(Action::RemoveFromGroups {
        tabs: vec![one.clone()],
    });
    strip(&h, &both, agents());
    assert_eq!(h.state().group_of(one.as_str()).unwrap().id, mirrored);
}

#[test]
fn extension_groups_move_split_panes_only_when_the_strip_names_every_pane() {
    let _scope = ControlScope::isolated();
    let h = Harness::new("split");
    let left = h.open_active("https://left.example/");
    let right = h.open_active("https://right.example/");
    h.act(Action::SplitTabs {
        tabs: vec![left.clone(), right.clone()],
        orientation: ardia_state::model::Orientation::Horizontal,
    });
    let l = session(&h, &left);
    let r = session(&h, &right);
    strip(&h, &[(l, Some("token")), (r, None)], agents());
    assert!(h.state().groups.is_empty());
    strip(&h, &[(l, Some("token")), (r, Some("token"))], agents());
    let group = h.state().group_of(left.as_str()).unwrap().id.clone();
    assert_eq!(h.state().group_of(right.as_str()).unwrap().id, group);
    strip(&h, &[(l, None), (r, Some("token"))], agents());
    assert_eq!(h.state().group_of(left.as_str()).unwrap().id, group);
    assert_eq!(h.state().group_of(right.as_str()).unwrap().id, group);
    strip(&h, &[(l, None), (r, None)], json!([]));
    assert!(h.state().groups.is_empty());
}

fn split_pair(h: &Harness) -> (TabId, TabId, i32, i32) {
    let left = h.open_active("https://left.example/");
    let right = h.open_active("https://right.example/");
    h.act(Action::SplitTabs {
        tabs: vec![left.clone(), right.clone()],
        orientation: ardia_state::model::Orientation::Horizontal,
    });
    let l = session(h, &left);
    let r = session(h, &right);
    let token = Some("token");
    strip(h, &[(l, token), (r, token)], agents());
    (left, right, l, r)
}

#[test]
fn a_pane_the_split_guard_kept_leaves_with_the_group_after_the_split_ends() {
    let _scope = ControlScope::isolated();
    let h = Harness::new("kept");
    let (left, _, l, r) = split_pair(&h);
    strip(&h, &[(l, None), (r, Some("token"))], agents());
    assert_eq!(h.state().groups.len(), 1);
    let split = h.state().split_of(left.as_str()).unwrap().id.clone();
    h.act(Action::Unsplit { split });
    strip(&h, &[(l, None), (r, None)], json!([]));
    assert!(h.state().groups.is_empty());
}

#[test]
fn a_split_conflict_still_applies_the_group_title_color_and_collapse() {
    let _scope = ControlScope::isolated();
    let h = Harness::new("looks");
    let (left, _, l, r) = split_pair(&h);
    let group = h.state().group_of(left.as_str()).unwrap().id.clone();
    let review = json!([{"id":"token", "title":"Review", "color":"red", "collapsed":false}]);
    strip(&h, &[(l, None), (r, Some("token"))], review.clone());
    strip(&h, &[(l, Some("token")), (r, Some("token"))], review);
    let state = h.state();
    let mirrored = &state.groups[&group];
    assert_eq!(mirrored.name, "Review");
    assert_eq!(mirrored.color, Some(ardia_state::groups::GroupColor::Red));
    assert!(!mirrored.collapsed);
}

#[test]
fn a_reordered_group_moves_after_a_split_held_pane_rejoins() {
    let _scope = ControlScope::isolated();
    let h = Harness::new("reorder");
    let anchor = h.open_active("https://anchor.example/");
    let left = h.open_active("https://left.example/");
    let right = h.open_active("https://right.example/");
    h.act(Action::SplitTabs {
        tabs: vec![left.clone(), right.clone()],
        orientation: ardia_state::model::Orientation::Horizontal,
    });
    let (c, l, r) = (
        session(&h, &anchor),
        session(&h, &left),
        session(&h, &right),
    );
    let token = Some("token");
    strip(&h, &[(c, None), (l, token), (r, token)], agents());
    strip(&h, &[(c, None), (l, None), (r, token)], agents());
    let split = h.state().split_of(left.as_str()).unwrap().id.clone();
    h.act(Action::Unsplit { split });
    strip(&h, &[(c, None), (r, token), (l, token)], agents());
    let state = h.state();
    let order = &state.window(h.window().as_str()).unwrap().tab_ids;
    let at = |id: &TabId| order.iter().position(|t| t == id).unwrap();
    assert!(at(&right) < at(&left), "{order:?}");
    assert_eq!(
        state.group_of(left.as_str()).unwrap().tab_ids,
        [right, left]
    );
}

#[test]
fn a_split_held_pane_leaves_once_the_split_ends_even_if_the_strip_is_unchanged() {
    let _scope = ControlScope::isolated();
    let h = Harness::new("released");
    let anchor = h.open_active("https://anchor.example/");
    let left = h.open_active("https://left.example/");
    let right = h.open_active("https://right.example/");
    h.act(Action::SplitTabs {
        tabs: vec![left.clone(), right.clone()],
        orientation: ardia_state::model::Orientation::Horizontal,
    });
    let (c, l, r) = (
        session(&h, &anchor),
        session(&h, &left),
        session(&h, &right),
    );
    let token = Some("token");
    strip(&h, &[(c, None), (l, token), (r, token)], agents());
    let kept = [(c, None), (l, None), (r, token)];
    strip(&h, &kept, agents());
    assert!(h.state().group_of(left.as_str()).is_some());
    let split = h.state().split_of(left.as_str()).unwrap().id.clone();
    h.act(Action::Unsplit { split });
    strip(&h, &kept, agents());
    let state = h.state();
    assert!(state.group_of(left.as_str()).is_none());
    assert_eq!(state.group_of(right.as_str()).unwrap().tab_ids, [right]);
}
