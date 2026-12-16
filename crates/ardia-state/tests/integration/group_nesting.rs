use crate::common;
use crate::common::{World, check_invariants};
use ardia_state::actions::Action;

fn named(w: &World, name: &str) -> ardia_state::GroupId {
    w.state
        .groups
        .values()
        .find(|g| g.name == name)
        .map(|g| g.id.clone())
        .expect("the group")
}

fn group(w: &mut World, tabs: &[&ardia_state::TabId], name: &str) -> ardia_state::GroupId {
    w.act(Action::GroupTabs {
        tabs: tabs.iter().map(|t| (*t).clone()).collect(),
        name: name.into(),
        pinned: false,
    });
    named(w, name)
}

#[test]
fn grouping_a_child_groups_tab_with_its_parents_tab_nests_in_the_parent() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "a.com");
    let b = w.open_tab(&win, "b.com");
    let c = w.open_tab(&win, "c.com");
    let outer = group(&mut w, &[&a, &b, &c], "Outer");
    let inner = group(&mut w, &[&a], "Inner");
    assert_eq!(w.state.groups[&inner].parent_id.as_ref(), Some(&outer));
    let made = group(&mut w, &[&a, &c], "Made");
    let g = &w.state.groups[&made];
    assert_eq!(
        g.parent_id.as_ref(),
        Some(&outer),
        "the shared parent holds it"
    );
    assert_eq!(w.state.groups[&outer].tab_ids.len(), 3);
    assert!(w.state.groups[&outer].tab_ids.contains(&b));
    assert!(
        !w.state.groups.contains_key(&inner),
        "the emptied child closes"
    );
    check_invariants(&w.state);
}

#[test]
fn grouping_across_a_sibling_child_takes_the_tab_out_of_that_child() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "a.com");
    let b = w.open_tab(&win, "b.com");
    let c = w.open_tab(&win, "c.com");
    let outer = group(&mut w, &[&a, &b, &c], "Outer");
    let inner = group(&mut w, &[&a, &b], "Inner");
    let made = group(&mut w, &[&b, &c], "Made");
    assert_eq!(
        w.state.groups[&made].parent_id.as_ref(),
        Some(&outer),
        "nests in the deepest group holding both"
    );
    assert_eq!(w.state.groups[&made].tab_ids, vec![b.clone(), c.clone()]);
    assert_eq!(w.state.groups[&inner].tab_ids, vec![a.clone()]);
    assert_eq!(w.state.groups[&outer].tab_ids, vec![a, b, c]);
    check_invariants(&w.state);
}

#[test]
fn grouping_inside_a_pinned_group_nests_and_stays_pinned() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "a.com");
    let b = w.open_tab(&win, "b.com");
    w.act(Action::GroupTabs {
        tabs: vec![a.clone(), b.clone()],
        name: "Outer".into(),
        pinned: true,
    });
    let outer = named(&w, "Outer");
    let inner = group(&mut w, &[&a], "Inner");
    let made = group(&mut w, &[&a, &b], "Made");
    let g = &w.state.groups[&made];
    assert_eq!(g.parent_id.as_ref(), Some(&outer));
    assert!(g.pinned, "a nested group takes its parent's pin");
    assert!(!w.state.groups.contains_key(&inner));
    check_invariants(&w.state);
}

#[test]
fn a_link_opened_from_a_nested_groups_tab_sits_next_to_its_opener() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "a.com");
    let b = w.open_tab(&win, "b.com");
    let c = w.open_tab(&win, "c.com");
    let outer = group(&mut w, &[&a, &b, &c], "Outer");
    let inner = group(&mut w, &[&a, &b], "Inner");
    let child = w
        .act(Action::NewTab {
            window: win.clone(),
            tab: ardia_state::actions::NewTab {
                url: Some("d.com".into()),
                opener: Some(a.clone()),
                ..Default::default()
            },
        })
        .tab
        .expect("a tab");
    let order = w.order(&win);
    let at = |t: &ardia_state::TabId| order.iter().position(|id| id == t).unwrap();
    assert_eq!(at(&child), at(&a) + 1, "right after its opener");
    assert_eq!(
        w.state.groups[&inner].tab_ids,
        vec![a.clone(), child.clone(), b.clone()]
    );
    assert_eq!(w.state.groups[&outer].tab_ids, vec![a, child, b, c]);
    check_invariants(&w.state);
}

#[test]
fn grouping_a_tab_inside_a_collapsed_group_keeps_it_tucked_away() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "a.com");
    let outer = group(&mut w, &[&a], "Outer");
    let b = w.open_tab(&win, "b.com");
    w.act(Action::UpdateGroup {
        group: outer.clone(),
        patch: ardia_state::GroupPatch {
            collapsed: Some(true),
            ..Default::default()
        },
    });
    assert_eq!(w.active(&win), b);
    let inner = group(&mut w, &[&a], "Inner");
    assert_eq!(w.state.groups[&inner].parent_id.as_ref(), Some(&outer));
    assert_eq!(
        w.state.groups[&outer].shown_tab_ids, None,
        "a new child group doesn't open a row under its collapsed parent"
    );
    check_invariants(&w.state);
}

fn chained_session(depth: usize) -> (serde_json::Map<String, serde_json::Value>, Vec<String>) {
    let mut w = World::new();
    let win = w.open();
    let tab = w.open_tab(&win, "deep.test");
    let other = w.open_tab(&win, "other.test");
    let first = group(&mut w, &[&tab], "Level 0");
    let mut doc = match w.state.to_session_value() {
        serde_json::Value::Object(doc) => doc,
        other => panic!("session is not an object: {other}"),
    };
    let groups = doc
        .get_mut("groups")
        .and_then(serde_json::Value::as_array_mut)
        .expect("saved groups");
    let template = groups[0].clone();
    groups.clear();
    let mut ids = Vec::with_capacity(depth);
    for level in 0..depth {
        let mut g = template.clone();
        let id = if level == 0 {
            first.to_string()
        } else {
            format!("chain-{level}")
        };
        g["id"] = serde_json::json!(id);
        g["name"] = serde_json::json!(format!("Level {level}"));
        g["parentId"] = match ids.last() {
            Some(parent) => serde_json::json!(parent),
            None => serde_json::Value::Null,
        };
        let members: Vec<&str> = if level == depth - 1 {
            vec![tab.as_str(), other.as_str()]
        } else {
            vec![tab.as_str()]
        };
        g["tabIds"] = serde_json::json!(members);
        groups.push(g);
        ids.push(id);
    }
    (doc, ids)
}

#[test]
fn a_ten_thousand_deep_chain_restores_quickly_within_the_nesting_limit() {
    let (doc, ids) = chained_session(10_000);
    let started = std::time::Instant::now();
    let (data, _) = ardia_state::persistence::session::session_from_doc(
        doc,
        ardia_state::persistence::session::LoadOptions::default(),
    );
    let (state, repaired) = ardia_state::BrowserState::hydrate(data, common::T0);
    let took = started.elapsed();
    assert!(took.as_secs_f64() < 5.0, "restoring took {took:?}");
    let limit = ardia_state::groups::MAX_GROUP_DEPTH;
    assert_eq!(state.groups.len(), limit + 1);
    for id in &ids[..=limit] {
        assert!(state.groups.contains_key(id.as_str()), "{id} was kept");
    }
    let deepest = &state.groups[ids[limit].as_str()];
    assert_eq!(
        ardia_state::groups::depth(&state.groups, deepest.id.as_str()),
        limit
    );
    assert_eq!(
        deepest.tab_ids.len(),
        2,
        "the deeper groups' tabs stay grouped"
    );
    assert!(repaired >= 10_000 - limit - 1);
    check_invariants(&state);
    let mut w = World::from_state(state);
    let win = w.state.window_order[0].clone();
    let started = std::time::Instant::now();
    let fresh = w.open_tab(&win, "fresh.test");
    w.act(Action::Navigate {
        tab: fresh,
        input: "https://fresh.test/next".into(),
    });
    assert!(started.elapsed().as_secs_f64() < 2.0);
}

#[test]
fn a_reopened_tab_takes_its_old_place_in_a_nested_group_and_its_parents() {
    for closed in 1..=2 {
        let mut w = World::new();
        let win = w.open();
        let a = w.open_tab(&win, "a.com");
        let b = w.open_tab(&win, "b.com");
        let c = w.open_tab(&win, "c.com");
        let d = w.open_tab(&win, "d.com");
        let e = w.open_tab(&win, "e.com");
        let members = [a.clone(), b.clone(), c.clone(), d.clone()];
        let outer = group(&mut w, &[&a, &b, &c, &d], "Outer");
        let inner = group(&mut w, &[&b, &c], "Inner");
        let before = w.order(&win);
        w.close(&[&members[closed]]);
        w.act(Action::ReopenClosed {
            window: Some(win.clone()),
        });
        let back = w.active(&win);
        let swap = |ids: &[ardia_state::TabId]| {
            ids.iter()
                .map(|id| {
                    if *id == members[closed] {
                        back.clone()
                    } else {
                        id.clone()
                    }
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            w.state.groups[&inner].tab_ids,
            swap(&[b.clone(), c.clone()]),
            "inner order after reopening member {closed}"
        );
        assert_eq!(
            w.state.groups[&outer].tab_ids,
            swap(&members),
            "outer order after reopening member {closed}"
        );
        assert_eq!(
            w.order(&win),
            swap(&before),
            "window order after reopening member {closed}"
        );
        assert_eq!(w.order(&win).last(), Some(&e));
        check_invariants(&w.state);
    }
}

#[test]
fn a_group_never_nests_past_the_limit() {
    let mut w = World::new();
    let win = w.open();
    let tabs: Vec<ardia_state::TabId> = (0..=ardia_state::groups::MAX_GROUP_DEPTH + 1)
        .map(|i| w.open_tab(&win, &format!("t{i}.test")))
        .collect();
    let mut chain = Vec::new();
    for level in 0..=ardia_state::groups::MAX_GROUP_DEPTH {
        let members: Vec<&ardia_state::TabId> = tabs[level..].iter().collect();
        chain.push(group(&mut w, &members, &format!("Level {level}")));
    }
    let deepest = chain.last().unwrap().clone();
    assert_eq!(
        ardia_state::groups::depth(&w.state.groups, deepest.as_str()),
        ardia_state::groups::MAX_GROUP_DEPTH
    );
    let loose = w.open_tab(&win, "loose.test");
    let side = group(&mut w, &[&loose], "Side");
    let refused = w.try_act(Action::MoveGroup {
        group: side.clone(),
        before: None,
        pinned: false,
        parent: Some(deepest.clone()),
    });
    assert!(
        refused.is_err(),
        "nesting under the deepest group is refused"
    );
    assert_eq!(w.state.groups[&side].parent_id, None);
    w.act(Action::GroupTabs {
        tabs: vec![tabs.last().unwrap().clone()],
        name: "Too deep".into(),
        pinned: false,
    });
    assert!(
        w.state.groups.values().all(|g| g.name != "Too deep"),
        "a group past the limit folds into the deepest one"
    );
    assert!(
        w.state.groups[&deepest]
            .tab_ids
            .contains(tabs.last().unwrap())
    );
    assert!(
        w.state
            .groups
            .keys()
            .all(|g| ardia_state::groups::depth(&w.state.groups, g.as_str())
                <= ardia_state::groups::MAX_GROUP_DEPTH)
    );
    check_invariants(&w.state);
}

#[test]
fn a_restored_group_lists_its_members_in_the_windows_tab_order() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "a.test");
    let b = w.open_tab(&win, "b.test");
    let id = group(&mut w, &[&a, &b], "Pair");
    let mut doc = w.state.to_session_value();
    let saved = doc["groups"]
        .as_array_mut()
        .expect("saved groups")
        .iter_mut()
        .find(|g| g["id"] == serde_json::json!(id.as_str()))
        .expect("the group");
    saved["tabIds"] = serde_json::json!([b.as_str(), a.as_str()]);
    let serde_json::Value::Object(doc) = doc else {
        panic!("session is not an object");
    };
    let (data, _) = ardia_state::persistence::session::session_from_doc(
        doc,
        ardia_state::persistence::session::LoadOptions::default(),
    );
    let state = ardia_state::BrowserState::from_session(data, common::T0);
    assert_eq!(state.groups[&id].tab_ids, vec![a, b]);
    check_invariants(&state);
}

#[test]
fn chromium_group_tokens_survive_closing_and_reopening_a_group_or_window() {
    for close_window in [false, true] {
        let mut w = World::new();
        let other = w.open();
        let win = w.open();
        let a = w.open_tab(&win, "a.test");
        let b = w.open_tab(&win, "b.test");
        let outer = group(&mut w, &[&a, &b], "Outer");
        let inner = group(&mut w, &[&a], "Inner");
        for (id, token) in [(&outer, "first"), (&inner, "second")] {
            w.act(Action::UpdateGroup {
                group: id.clone(),
                patch: ardia_state::GroupPatch {
                    chromium_group_id: Some(token.into()),
                    ..Default::default()
                },
            });
        }
        if close_window {
            w.act(Action::CloseWindow { window: win });
        } else {
            w.act(Action::CloseGroup { group: outer });
        }
        w.state = common::reloaded(&w.state, w.now);
        w.act(Action::ReopenClosed {
            window: Some(other),
        });
        for (name, token) in [("Outer", "first"), ("Inner", "second")] {
            assert_eq!(
                w.state.groups[&named(&w, name)].chromium_group_id(),
                Some(token)
            );
        }
        check_invariants(&w.state);
    }
}

#[test]
fn reopening_an_older_copy_keeps_the_live_chromium_group_as_import_target() {
    for close_window in [false, true] {
        let mut w = World::new();
        let other = w.open();
        let win = w.open();
        let imported = |w: &mut World, window: &ardia_state::WindowId, name: &str| {
            let tab = w.open_tab(window, "a.test");
            let id = group(w, &[&tab], name);
            w.act(Action::UpdateGroup {
                group: id.clone(),
                patch: ardia_state::GroupPatch {
                    chromium_group_id: Some("source".into()),
                    ..Default::default()
                },
            });
            id
        };
        let original = imported(&mut w, &win, "Original");
        if close_window {
            w.act(Action::CloseWindow { window: win });
        } else {
            w.act(Action::CloseGroup { group: original });
        }
        let live = imported(&mut w, &other, "Live");
        w.act(Action::ReopenClosed {
            window: Some(other),
        });
        assert_eq!(w.state.groups[&live].chromium_group_id(), Some("source"));
        let restored = &w.state.groups[&named(&w, "Original")];
        assert_eq!(restored.tab_ids.len(), 1);
        assert_eq!(restored.chromium_group_id(), None);
        check_invariants(&w.state);
    }
}
