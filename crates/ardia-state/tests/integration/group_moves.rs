use crate::common::{World, check_invariants};
use ardia_state::actions::{Action, can_move_group};

fn group_of(w: &World, name: &str) -> ardia_state::GroupId {
    w.state
        .groups
        .values()
        .find(|g| g.name == name)
        .map(|g| g.id.clone())
        .expect("the group")
}

#[test]
fn a_dragged_group_moves_as_one_block_before_a_tab() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "a.com");
    let b = w.open_tab(&win, "b.com");
    let c = w.open_tab(&win, "c.com");
    let d = w.open_tab(&win, "d.com");
    w.act(Action::CreateGroup {
        tabs: vec![c.clone(), d.clone()],
        name: "Late".into(),
    });
    let late = group_of(&w, "Late");
    w.act(Action::MoveGroup {
        group: late.clone(),
        before: Some(a.clone()),
        pinned: false,
        parent: None,
    });
    let order = w.order(&win);
    let at = |t| order.iter().position(|id| id == t).unwrap();
    assert_eq!(at(&d), at(&c) + 1);
    assert_eq!(at(&a), at(&d) + 1);
    assert!(at(&b) > at(&a));
    assert_eq!(w.state.groups[&late].tab_ids, vec![c, d]);
    check_invariants(&w.state);
}

#[test]
fn a_group_dropped_into_another_nests_and_pins_with_it() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "a.com");
    let b = w.open_tab(&win, "b.com");
    let c = w.open_tab(&win, "c.com");
    w.act(Action::CreateGroup {
        tabs: vec![a],
        name: "Outer".into(),
    });
    w.act(Action::CreateGroup {
        tabs: vec![b.clone(), c],
        name: "Inner".into(),
    });
    let outer = group_of(&w, "Outer");
    let inner = group_of(&w, "Inner");
    w.act(Action::UpdateGroup {
        group: outer.clone(),
        patch: ardia_state::GroupPatch {
            pinned: Some(true),
            ..Default::default()
        },
    });
    w.act(Action::MoveGroup {
        group: inner.clone(),
        before: None,
        pinned: false,
        parent: Some(outer.clone()),
    });
    let g = &w.state.groups[&inner];
    assert_eq!(g.parent_id.as_ref(), Some(&outer));
    assert!(g.pinned, "a nested group takes its parent's pin");
    assert!(w.state.groups[&outer].tab_ids.contains(&b));
    assert!(
        !can_move_group(&w.state.groups, &outer, None, Some(&inner)),
        "no loops"
    );
    assert!(
        w.try_act(Action::MoveGroup {
            group: inner.clone(),
            before: Some(b),
            pinned: false,
            parent: None
        })
        .is_err()
    );
    check_invariants(&w.state);
}

#[test]
fn a_nested_group_can_leave_its_only_child_parent() {
    let mut w = World::new();
    let win = w.open();
    let inner_tab = w.open_tab(&win, "inner.com");
    w.act(Action::GroupTabs {
        tabs: vec![inner_tab.clone()],
        name: "Outer".into(),
        pinned: false,
    });
    w.act(Action::GroupTabs {
        tabs: vec![inner_tab.clone()],
        name: "Inner".into(),
        pinned: false,
    });
    let outer = group_of(&w, "Outer");
    let inner = group_of(&w, "Inner");
    w.act(Action::MoveGroup {
        group: inner.clone(),
        before: None,
        pinned: false,
        parent: None,
    });
    assert!(!w.state.groups.contains_key(&outer));
    assert_eq!(w.state.groups[&inner].parent_id, None);
    assert_eq!(w.state.groups[&inner].tab_ids, vec![inner_tab]);
    check_invariants(&w.state);
}

#[test]
fn a_batched_tab_placed_after_a_tab_dropped_into_a_folder_stays_out_of_the_folder() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "a.test");
    let b = w.open_tab(&win, "b.test");
    w.act(Action::CreateGroup {
        tabs: vec![a.clone(), b.clone()],
        name: "Folder".into(),
    });
    let group = w.state.group_of(a.as_str()).expect("a folder").id.clone();
    let at = w
        .order(&win)
        .iter()
        .position(|t| *t == a)
        .expect("a is listed");
    let store = ardia_state::store::BrowserStore::in_memory(
        w.state.clone(),
        ardia_state::ids::IdGen::with_launch("batch"),
    );
    let mut placed = Vec::new();
    store
        .dispatch_batch_with(|tx| {
            let x = tx
                .run_batch_action(Action::NewTab {
                    window: win.clone(),
                    tab: ardia_state::NewTab {
                        url: Some("x.test".into()),
                        background: true,
                        index: Some(at),
                        group: Some(group.clone()),
                        ..ardia_state::NewTab::default()
                    },
                })?
                .tab
                .clone()
                .expect("x opened");
            let y = tx
                .run_batch_action(Action::NewTab {
                    window: win.clone(),
                    tab: ardia_state::NewTab {
                        url: Some("y.test".into()),
                        background: true,
                        after: Some(x.clone()),
                        ..ardia_state::NewTab::default()
                    },
                })?
                .tab
                .clone()
                .expect("y opened");
            placed = vec![x, y];
            Ok(())
        })
        .expect("the batch applies");
    let state = store.snapshot();
    let [x, y] = [placed[0].clone(), placed[1].clone()];
    let order: Vec<_> = state.windows[&win]
        .tab_ids
        .iter()
        .filter(|t| [&x, &a, &b, &y].contains(t))
        .cloned()
        .collect();
    assert_eq!(order, [x, a, b, y.clone()], "the folder stays in one piece");
    assert!(
        state.group_of(y.as_str()).is_none(),
        "y never joined the folder"
    );
    check_invariants(&state);
}
