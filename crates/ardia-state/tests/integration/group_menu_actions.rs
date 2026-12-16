use crate::common::{World, check_invariants};
use ardia_state::actions::Action;
use ardia_state::model::{Orientation, TabPage};

fn grouped(w: &mut World) -> (ardia_state::WindowId, ardia_state::GroupId) {
    let win = w.open();
    let a = w.open_tab(&win, "a.com");
    let b = w.open_tab(&win, "b.com");
    w.act(Action::CreateGroup {
        tabs: vec![a, b],
        name: "Reading".into(),
    });
    let group = w.state.groups.keys().next().cloned().expect("a group");
    (win, group)
}

#[test]
fn deleting_a_group_files_it_under_recently_deleted() {
    let mut w = World::new();
    let (_, group) = grouped(&mut w);
    w.act(Action::DeleteGroup { group });
    assert!(w.state.groups.is_empty());
    assert!(w.state.closed.groups.is_empty());
    assert_eq!(w.state.closed.deleted_groups.len(), 1);
    check_invariants(&w.state);
}

#[test]
fn duplicating_a_group_copies_its_tabs_and_look() {
    let mut w = World::new();
    let (win, group) = grouped(&mut w);
    w.act(Action::UpdateGroup {
        group: group.clone(),
        patch: ardia_state::GroupPatch {
            color: Some(Some(ardia_state::groups::GroupColor::Blue)),
            ..Default::default()
        },
    });
    w.act(Action::DuplicateGroup {
        group: group.clone(),
    });
    assert_eq!(w.state.groups.len(), 2);
    let copy = w
        .state
        .groups
        .values()
        .find(|g| g.id != group)
        .expect("a copy");
    assert_eq!(copy.name, "Reading");
    assert_eq!(copy.color, Some(ardia_state::groups::GroupColor::Blue));
    assert_eq!(copy.tab_ids.len(), 2);
    assert_eq!(
        w.urls(&win),
        [
            "",
            "https://a.com",
            "https://b.com",
            "https://a.com",
            "https://b.com"
        ]
    );
    check_invariants(&w.state);
}

#[test]
fn duplicating_a_group_leaves_the_original_split_live_and_the_copies_idle() {
    let mut w = World::new();
    let (win, group) = grouped(&mut w);
    let sources = w.state.groups[&group].tab_ids.clone();
    w.act(Action::SplitTabs {
        tabs: sources.clone(),
        orientation: Orientation::Horizontal,
    });
    w.act(Action::RenameTab {
        tab: sources[0].clone(),
        title: Some("Reference".into()),
    });
    w.act(Action::SetMuted {
        tab: sources[1].clone(),
        muted: true,
    });
    let active = w.active(&win);
    let splits = w.state.splits.clone();
    let copy = w.act(Action::DuplicateGroup { group }).group.unwrap();
    let copies = w.state.groups[&copy].tab_ids.clone();
    assert_eq!(w.active(&win), active);
    assert_eq!(w.state.splits, splits);
    assert_eq!(copies.len(), sources.len());
    for (source, copy) in sources.iter().zip(&copies) {
        let original = &w.state.tabs[source];
        let copied = &w.state.tabs[copy];
        assert!(original.page.has_page());
        assert_eq!(copied.page, TabPage::IDLE);
        assert!(copied.unseen);
        assert_eq!(copied.restored_at, None);
        let mut expected = original.snapshot();
        expected.last_active_at = Some(w.now);
        assert_eq!(copied.snapshot(), expected);
    }

    w.act(Action::Navigate {
        tab: copies[0].clone(),
        input: "https://next.example/".into(),
    });
    assert_eq!(
        w.state.tabs[&copies[0]].page.navigation(),
        Some("https://next.example/")
    );
    assert_eq!(w.state.tabs[&copies[1]].page, TabPage::IDLE);
    assert_eq!(w.active(&win), active);
    check_invariants(&w.state);
}

#[test]
fn a_nested_group_opens_one_new_tab_inside_its_parent() {
    let mut w = World::new();
    let (win, group) = grouped(&mut w);
    w.act(Action::NewNestedGroup {
        parent: group.clone(),
    });
    let child = w
        .state
        .groups
        .values()
        .find(|g| g.id != group)
        .expect("a nested group");
    assert_eq!(child.parent_id.as_ref(), Some(&group));
    assert_eq!(child.tab_ids.len(), 1);
    assert!(w.state.groups[&group].tab_ids.contains(&child.tab_ids[0]));
    assert_eq!(w.active(&win), child.tab_ids[0]);
    check_invariants(&w.state);
}

#[test]
fn duplicating_a_group_rebuilds_its_nested_groups() {
    let mut w = World::new();
    let (_, group) = grouped(&mut w);
    w.act(Action::NewNestedGroup {
        parent: group.clone(),
    });
    let child = w
        .state
        .groups
        .values()
        .find(|g| g.parent_id.as_ref() == Some(&group))
        .map(|g| g.id.clone())
        .expect("a child");
    w.act(Action::UpdateGroup {
        group: child,
        patch: ardia_state::GroupPatch {
            name: Some("Inner".into()),
            ..Default::default()
        },
    });
    w.act(Action::DuplicateGroup {
        group: group.clone(),
    });
    assert_eq!(w.state.groups.len(), 4);
    let copy = w
        .state
        .groups
        .values()
        .find(|g| g.id != group && g.parent_id.is_none())
        .expect("a copy");
    let inner = w
        .state
        .groups
        .values()
        .find(|g| g.parent_id.as_ref() == Some(&copy.id))
        .expect("a copied child");
    assert_eq!(inner.name, "Inner");
    assert_eq!(inner.tab_ids.len(), 1);
    assert!(copy.tab_ids.contains(&inner.tab_ids[0]));
    check_invariants(&w.state);
}

#[test]
fn moving_a_group_to_another_window_keeps_it_together() {
    let mut w = World::new();
    let (_, group) = grouped(&mut w);
    let other = w.open();
    w.act(Action::MoveGroupToWindow {
        group: group.clone(),
        window: other.clone(),
    });
    let moved = &w.state.groups[&group];
    assert_eq!(moved.window_id, other);
    assert_eq!(moved.tab_ids.len(), 2);
    assert!(
        moved
            .tab_ids
            .iter()
            .all(|t| w.state.tabs[t].window_id == other)
    );
    check_invariants(&w.state);
}

#[test]
fn duplicating_a_nested_folder_keeps_its_record_parent_and_descendants() {
    for pinned in [false, true] {
        let mut w = World::new();
        let win = w.open();
        let a1 = w.open_tab(&win, "a1.com");
        let b1 = w.open_tab(&win, "b1.com");
        let g1 = w.open_tab(&win, "g1.com");
        let g2 = w.open_tab(&win, "g2.com");
        let b2 = w.open_tab(&win, "b2.com");
        let a2 = w.open_tab(&win, "a2.com");
        let parent = w
            .act(Action::GroupTabs {
                tabs: vec![a1, b1.clone(), g1.clone(), g2.clone(), b2.clone(), a2],
                name: "Parent".into(),
                pinned,
            })
            .group
            .expect("parent");
        let child = w
            .act(Action::CreateGroup {
                tabs: vec![b1, g1.clone(), g2.clone(), b2],
                name: "Child".into(),
            })
            .group
            .expect("child");
        let grand = w
            .act(Action::CreateGroup {
                tabs: vec![g1, g2],
                name: "Grand".into(),
            })
            .group
            .expect("grand");
        assert_eq!(w.state.groups[&child].parent_id.as_ref(), Some(&parent));
        assert_eq!(w.state.groups[&grand].parent_id.as_ref(), Some(&child));

        let copy = w
            .act(Action::DuplicateGroup { group: child })
            .group
            .expect("duplicated child id");
        let copied = w
            .state
            .groups
            .get(&copy)
            .expect("duplicated nested group must remain in state.groups");
        assert_eq!(copied.name, "Child");
        assert_eq!(copied.parent_id.as_ref(), Some(&parent));
        assert_eq!(copied.pinned, pinned);
        let urls_of = |ids: &[ardia_state::TabId]| -> Vec<&str> {
            ids.iter().map(|id| w.state.tabs[id].url.as_str()).collect()
        };
        assert_eq!(
            urls_of(&copied.tab_ids),
            vec![
                "https://b1.com",
                "https://g1.com",
                "https://g2.com",
                "https://b2.com",
            ]
        );
        let grand_copy = w
            .state
            .groups
            .values()
            .find(|g| g.parent_id.as_ref() == Some(&copy))
            .expect("copied grandchild");
        assert_eq!(grand_copy.name, "Grand");
        assert_eq!(
            urls_of(&grand_copy.tab_ids),
            vec!["https://g1.com", "https://g2.com"]
        );
        assert_eq!(
            urls_of(&w.state.groups[&parent].tab_ids),
            vec![
                "https://a1.com",
                "https://b1.com",
                "https://g1.com",
                "https://g2.com",
                "https://b2.com",
                "https://b1.com",
                "https://g1.com",
                "https://g2.com",
                "https://b2.com",
                "https://a2.com",
            ]
        );
        check_invariants(&w.state);
    }
}

#[test]
fn reopening_a_nested_folder_keeps_its_position_between_siblings() {
    for pinned in [false, true] {
        let mut w = World::new();
        let win = w.open();
        let a = w.open_tab(&win, "a.com");
        let b1 = w.open_tab(&win, "b1.com");
        let b2 = w.open_tab(&win, "b2.com");
        let c = w.open_tab(&win, "c.com");
        let parent = w
            .act(Action::GroupTabs {
                tabs: vec![a.clone(), b1.clone(), b2.clone(), c.clone()],
                name: "Parent".into(),
                pinned,
            })
            .group
            .expect("parent");
        let child = w
            .act(Action::CreateGroup {
                tabs: vec![b1.clone(), b2.clone()],
                name: "Child".into(),
            })
            .group
            .expect("child");
        w.act(Action::ArrangeTabs {
            window: win.clone(),
            tabs: vec![a.clone(), b1.clone(), b2.clone(), c.clone()],
            moved: vec![a, b1, b2, c],
        });

        w.act(Action::CloseGroup { group: child });
        w.act(Action::ReopenClosed { window: Some(win) });

        let reopened = w
            .state
            .groups
            .values()
            .find(|g| g.name == "Child")
            .cloned()
            .expect("reopened child");
        assert_eq!(reopened.parent_id.as_ref(), Some(&parent));
        let urls_of = |ids: &[ardia_state::TabId]| -> Vec<&str> {
            ids.iter().map(|id| w.state.tabs[id].url.as_str()).collect()
        };
        assert_eq!(
            urls_of(&reopened.tab_ids),
            vec!["https://b1.com", "https://b2.com"]
        );
        assert_eq!(
            urls_of(&w.state.groups[&parent].tab_ids),
            vec![
                "https://a.com",
                "https://b1.com",
                "https://b2.com",
                "https://c.com",
            ],
            "reopened nested folder must stay between siblings A and C (pinned={pinned})"
        );
        check_invariants(&w.state);
    }
}

#[test]
fn reopening_a_child_never_moves_its_moved_surviving_parent() {
    for pinned in [false, true] {
        let mut w = World::new();
        let win = w.open();
        let b1 = w.open_tab(&win, "b1.com");
        let b2 = w.open_tab(&win, "b2.com");
        let d = w.open_tab(&win, "d.com");
        let u1 = w.open_tab(&win, "u1.com");
        let u2 = w.open_tab(&win, "u2.com");
        if pinned {
            w.act(Action::SetPin {
                tab: u1.clone(),
                pin: Some(ardia_state::model::TabPin::Row),
            });
            w.act(Action::SetPin {
                tab: u2.clone(),
                pin: Some(ardia_state::model::TabPin::Row),
            });
        }
        let parent = w
            .act(Action::GroupTabs {
                tabs: vec![b1.clone(), b2.clone(), d.clone()],
                name: "Parent".into(),
                pinned,
            })
            .group
            .expect("parent");
        let child = w
            .act(Action::CreateGroup {
                tabs: vec![b1.clone(), b2.clone()],
                name: "Child".into(),
            })
            .group
            .expect("child");
        w.act(Action::ArrangeTabs {
            window: win.clone(),
            tabs: vec![b1.clone(), b2.clone(), d.clone(), u1.clone(), u2.clone()],
            moved: vec![b1, b2, d.clone(), u1.clone(), u2.clone()],
        });

        w.act(Action::CloseGroup { group: child });
        w.act(Action::ArrangeTabs {
            window: win.clone(),
            tabs: vec![u1.clone(), u2.clone(), d.clone()],
            moved: vec![u1, u2, d],
        });

        w.act(Action::ReopenClosed {
            window: Some(win.clone()),
        });

        let lane_urls: Vec<&str> = w.state.windows[&win]
            .tab_ids
            .iter()
            .map(|id| &w.state.tabs[id])
            .filter(|t| !t.url.is_empty())
            .map(|t| t.url.as_str())
            .collect();
        assert_eq!(
            lane_urls,
            vec![
                "https://u1.com",
                "https://u2.com",
                "https://b1.com",
                "https://b2.com",
                "https://d.com",
            ],
            "reopening closed child must not pull its moved surviving parent backward (pinned={pinned})"
        );
        let reopened = w
            .state
            .groups
            .values()
            .find(|g| g.name == "Child")
            .expect("reopened child");
        assert_eq!(reopened.parent_id.as_ref(), Some(&parent));
        check_invariants(&w.state);
    }
}

#[test]
fn reopening_a_child_inherits_surviving_parents_current_pinned_state() {
    let mut w = World::new();
    let win = w.open();
    let b1 = w.open_tab(&win, "b1.com");
    let b2 = w.open_tab(&win, "b2.com");
    let d = w.open_tab(&win, "d.com");
    let u1 = w.open_tab(&win, "u1.com");
    let parent = w
        .act(Action::GroupTabs {
            tabs: vec![b1.clone(), b2.clone(), d.clone()],
            name: "Parent".into(),
            pinned: true,
        })
        .group
        .expect("pinned parent");
    let child = w
        .act(Action::CreateGroup {
            tabs: vec![b1, b2],
            name: "Child".into(),
        })
        .group
        .expect("pinned child");

    w.act(Action::CloseGroup { group: child });
    w.act(Action::UpdateGroup {
        group: parent.clone(),
        patch: ardia_state::GroupPatch {
            pinned: Some(false),
            ..Default::default()
        },
    });
    w.act(Action::ArrangeTabs {
        window: win.clone(),
        tabs: vec![u1.clone(), d.clone()],
        moved: vec![u1, d],
    });

    w.act(Action::ReopenClosed {
        window: Some(win.clone()),
    });

    let reopened = w
        .state
        .groups
        .values()
        .find(|g| g.name == "Child")
        .expect("reopened child");
    assert_eq!(reopened.parent_id.as_ref(), Some(&parent));
    assert!(
        !reopened.pinned,
        "reopened child must inherit its surviving parent's current unpinned state"
    );
    let urls: Vec<&str> = w.state.windows[&win]
        .tab_ids
        .iter()
        .map(|id| w.state.tabs[id].url.as_str())
        .filter(|u| !u.is_empty())
        .collect();
    assert_eq!(
        urls,
        vec![
            "https://u1.com",
            "https://b1.com",
            "https://b2.com",
            "https://d.com",
        ],
        "reopening an unpinned parent's previously-pinned child must not drag the parent ahead of u1"
    );
    check_invariants(&w.state);
}

#[test]
fn reopening_a_child_in_another_window_stays_inside_moved_surviving_parent() {
    let mut w = World::new();
    let win1 = w.open();
    let b1 = w.open_tab(&win1, "b1.com");
    let b2 = w.open_tab(&win1, "b2.com");
    let d = w.open_tab(&win1, "d.com");
    let parent = w
        .act(Action::GroupTabs {
            tabs: vec![b1.clone(), b2.clone(), d.clone()],
            name: "Parent".into(),
            pinned: false,
        })
        .group
        .expect("parent");
    let child = w
        .act(Action::CreateGroup {
            tabs: vec![b1, b2],
            name: "Child".into(),
        })
        .group
        .expect("child");
    w.act(Action::CloseGroup { group: child });

    let win2 = w.open();
    let u1 = w.open_tab(&win2, "u1.com");
    w.act(Action::MoveGroupToWindow {
        group: parent.clone(),
        window: win2.clone(),
    });
    w.act(Action::ArrangeTabs {
        window: win2.clone(),
        tabs: vec![u1.clone(), d.clone()],
        moved: vec![u1, d],
    });
    w.act(Action::CloseWindow { window: win1 });
    w.act(Action::UpdateSettings {
        patch: ardia_state::settings::SettingsPatch::new()
            .set("newTabPosition", serde_json::json!("top")),
        from_sync: false,
    });

    w.act(Action::ReopenClosed {
        window: Some(win2.clone()),
    });

    let reopened = w
        .state
        .groups
        .values()
        .find(|g| g.name == "Child")
        .expect("reopened child");
    assert_eq!(reopened.parent_id.as_ref(), Some(&parent));
    let urls: Vec<&str> = w.state.windows[&win2]
        .tab_ids
        .iter()
        .map(|id| w.state.tabs[id].url.as_str())
        .filter(|u| !u.is_empty())
        .collect();
    assert_eq!(
        urls,
        vec![
            "https://u1.com",
            "https://d.com",
            "https://b1.com",
            "https://b2.com",
        ],
        "reopening a child in another window under Top must clamp inside its surviving parent"
    );
    check_invariants(&w.state);
}
