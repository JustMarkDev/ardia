use crate::common::{World, check_invariants, reloaded};
use ardia_state::actions::{Action, GroupPatch, NewTab};
use ardia_state::groups::GroupColor;
use ardia_state::model::{Orientation, TabPin};
use ardia_state::splits::SplitSide;
use ardia_state::windows::WindowKind;
use ardia_state::{GroupId, SplitId, TabId, WindowId};

fn window_at(w: &mut World, url: &str) -> WindowId {
    w.act(Action::OpenWindow {
        kind: WindowKind::Main,
        profile: None,
        url: Some(url.into()),
        frame: None,
    })
    .window
    .expect("a window")
}

fn open_bg(w: &mut World, win: &WindowId, url: &str) -> TabId {
    w.act(Action::NewTab {
        window: win.clone(),
        tab: NewTab {
            url: Some(url.into()),
            background: true,
            ..NewTab::default()
        },
    })
    .tab
    .expect("a tab")
}

fn make_folder(
    w: &mut World,
    tabs: &[&TabId],
    name: &str,
    pinned: bool,
    color: Option<GroupColor>,
    icon: Option<&str>,
) -> GroupId {
    let id = w
        .act(Action::GroupTabs {
            tabs: tabs.iter().map(|t| (*t).clone()).collect(),
            name: name.into(),
            pinned,
        })
        .group
        .expect("a group");
    if color.is_some() || icon.is_some() {
        w.act(Action::UpdateGroup {
            group: id.clone(),
            patch: GroupPatch {
                color: color.map(Some),
                icon: icon.map(|s| Some(s.to_owned())),
                ..GroupPatch::default()
            },
        });
    }
    id
}

fn split_id_of(w: &World, tab: &TabId) -> SplitId {
    w.state
        .split_of(tab.as_str())
        .expect("tab should be in a split")
        .id
        .clone()
}

fn group_id_of(w: &World, tab: &TabId) -> Option<GroupId> {
    w.state.group_of(tab.as_str()).map(|g| g.id.clone())
}

#[test]
fn unsplitting_sole_tab_pinned_folder_onto_unpinned_tab_preserves_folder_and_locations() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://home.test/");
    let lead_pin = open_bg(&mut w, &win, "https://p1.test/");
    let sole = open_bg(&mut w, &win, "https://docs.test/");
    let tail_pin = open_bg(&mut w, &win, "https://p2.test/");
    let loose = open_bg(&mut w, &win, "https://loose.test/");
    w.set_pin(&lead_pin, Some(TabPin::Row));
    let folder = make_folder(
        &mut w,
        &[&sole],
        "Docs",
        true,
        Some(GroupColor::Blue),
        Some("book"),
    );
    w.set_pin(&tail_pin, Some(TabPin::Row));
    let order_before = w.order(&win);
    let pin_key_before = w.state.groups[&folder].pin_key().to_owned();
    let home_before = w.state.tabs[&sole].pinned_url.clone();

    w.act(Action::DropIntoSplit {
        tab: sole.clone(),
        anchor: loose.clone(),
        side: SplitSide::Left,
    });
    check_invariants(&w.state);
    let split = split_id_of(&w, &sole);

    w.act(Action::Unsplit { split });
    check_invariants(&w.state);

    let restored = w
        .state
        .groups
        .get(&folder)
        .expect("original sole-member pinned folder must be preserved");
    assert_eq!(restored.name, "Docs");
    assert!(restored.pinned);
    assert_eq!(restored.color, Some(GroupColor::Blue));
    assert_eq!(restored.icon.as_deref(), Some("book"));
    assert_eq!(restored.pin_key(), pin_key_before);
    assert_eq!(restored.tab_ids, vec![sole.clone()]);
    assert_eq!(group_id_of(&w, &sole), Some(folder));
    assert_eq!(group_id_of(&w, &loose), None);
    assert_eq!(w.state.tabs[&sole].pinned_url, home_before);
    assert_eq!(w.state.tabs[&loose].pin, None);
    assert_eq!(w.state.tabs[&loose].pinned_url, None);
    assert_eq!(w.order(&win), order_before);
}

#[test]
fn unsplitting_unpinned_tab_onto_sole_tab_pinned_folder_restores_both_locations() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://home.test/");
    let sole = open_bg(&mut w, &win, "https://docs.test/");
    let u1 = open_bg(&mut w, &win, "https://u1.test/");
    let loose = open_bg(&mut w, &win, "https://loose.test/");
    let u2 = open_bg(&mut w, &win, "https://u2.test/");
    let folder = make_folder(&mut w, &[&sole], "Docs", true, None, None);
    let order_before = w.order(&win);

    w.act(Action::DropIntoSplit {
        tab: loose.clone(),
        anchor: sole.clone(),
        side: SplitSide::Right,
    });
    assert_eq!(group_id_of(&w, &loose), Some(folder.clone()));
    check_invariants(&w.state);

    let split = split_id_of(&w, &sole);
    w.act(Action::Unsplit { split });
    check_invariants(&w.state);

    assert_eq!(group_id_of(&w, &sole), Some(folder.clone()));
    assert_eq!(w.state.groups[&folder].tab_ids, vec![sole]);
    assert_eq!(group_id_of(&w, &loose), None);
    assert_eq!(w.state.tabs[&loose].pin, None);
    assert_eq!(w.state.tabs[&loose].pinned_url, None);
    assert!(w.state.tabs.contains_key(&u1));
    assert!(w.state.tabs.contains_key(&u2));
    assert_eq!(w.order(&win), order_before);
}

#[test]
fn unsplitting_tabs_from_two_different_folders_restores_both_folders() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://home.test/");
    let a = open_bg(&mut w, &win, "https://a.test/");
    let b = open_bg(&mut w, &win, "https://b.test/");
    let f1 = make_folder(&mut w, &[&a], "Work", true, Some(GroupColor::Green), None);
    let f2 = make_folder(
        &mut w,
        &[&b],
        "Reading",
        false,
        Some(GroupColor::Purple),
        None,
    );
    let order_before = w.order(&win);

    let split = w
        .act(Action::SplitTabs {
            tabs: vec![a.clone(), b.clone()],
            orientation: Orientation::Horizontal,
        })
        .split
        .expect("a split");
    check_invariants(&w.state);

    w.act(Action::Unsplit { split });
    check_invariants(&w.state);

    assert_eq!(group_id_of(&w, &a), Some(f1.clone()));
    assert_eq!(group_id_of(&w, &b), Some(f2.clone()));
    assert_eq!(w.state.groups[&f1].name, "Work");
    assert!(w.state.groups[&f1].pinned);
    assert_eq!(w.state.groups[&f1].tab_ids, vec![a]);
    assert_eq!(w.state.groups[&f2].name, "Reading");
    assert!(!w.state.groups[&f2].pinned);
    assert_eq!(w.state.groups[&f2].color, Some(GroupColor::Purple));
    assert_eq!(w.state.groups[&f2].tab_ids, vec![b]);
    assert_eq!(w.order(&win), order_before);
}

#[test]
fn unsplitting_nested_sole_member_folder_restores_full_ancestry() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://home.test/");
    let deep = open_bg(&mut w, &win, "https://deep.test/");
    let loose = open_bg(&mut w, &win, "https://loose.test/");
    let outer = make_folder(&mut w, &[&deep], "Outer", true, Some(GroupColor::Red), None);
    let inner = make_folder(
        &mut w,
        &[&deep],
        "Inner",
        true,
        Some(GroupColor::Cyan),
        Some("folder"),
    );
    assert_eq!(w.state.groups[&inner].parent_id, Some(outer.clone()));
    let order_before = w.order(&win);

    w.act(Action::DropIntoSplit {
        tab: deep.clone(),
        anchor: loose.clone(),
        side: SplitSide::Right,
    });
    check_invariants(&w.state);

    let split = split_id_of(&w, &deep);
    w.act(Action::Unsplit { split });
    check_invariants(&w.state);

    let restored_outer = w.state.groups.get(&outer).expect("outer folder restored");
    let restored_inner = w.state.groups.get(&inner).expect("inner folder restored");
    assert_eq!(restored_outer.name, "Outer");
    assert!(restored_outer.pinned);
    assert_eq!(restored_outer.parent_id, None);
    assert_eq!(restored_outer.tab_ids, vec![deep.clone()]);
    assert_eq!(restored_inner.name, "Inner");
    assert!(restored_inner.pinned);
    assert_eq!(restored_inner.parent_id, Some(outer));
    assert_eq!(restored_inner.tab_ids, vec![deep.clone()]);
    assert_eq!(group_id_of(&w, &deep), Some(inner));
    assert_eq!(group_id_of(&w, &loose), None);
    assert_eq!(w.order(&win), order_before);
}

#[test]
fn remove_from_split_restores_origins_for_two_and_three_pane_splits() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://home.test/");
    let a = open_bg(&mut w, &win, "https://a.test/");
    let b = open_bg(&mut w, &win, "https://b.test/");
    let c = open_bg(&mut w, &win, "https://c.test/");
    let f1 = make_folder(&mut w, &[&a], "F1", true, None, None);
    let f2 = make_folder(&mut w, &[&b], "F2", false, None, None);

    w.act(Action::SplitTabs {
        tabs: vec![a.clone(), b.clone(), c.clone()],
        orientation: Orientation::Horizontal,
    });
    check_invariants(&w.state);

    w.act(Action::RemoveFromSplit { tab: b.clone() });
    check_invariants(&w.state);
    assert_eq!(group_id_of(&w, &b), Some(f2.clone()));
    assert_eq!(w.state.groups[&f2].tab_ids, vec![b.clone()]);
    assert!(w.state.split_of(a.as_str()).is_some());

    w.act(Action::RemoveFromSplit { tab: a.clone() });
    check_invariants(&w.state);
    assert!(w.state.splits.is_empty());
    assert_eq!(group_id_of(&w, &a), Some(f1.clone()));
    assert_eq!(w.state.groups[&f1].tab_ids, vec![a]);
    assert_eq!(group_id_of(&w, &c), None);
    assert_eq!(w.state.tabs[&c].pin, None);
    assert_eq!(w.state.tabs[&c].pinned_url, None);
}

#[test]
fn closing_partner_pane_restores_surviving_panes_original_folder() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://home.test/");
    let sole = open_bg(&mut w, &win, "https://docs.test/");
    let loose = open_bg(&mut w, &win, "https://loose.test/");
    let folder = make_folder(&mut w, &[&sole], "Docs", true, None, None);

    w.act(Action::DropIntoSplit {
        tab: sole.clone(),
        anchor: loose.clone(),
        side: SplitSide::Right,
    });
    check_invariants(&w.state);

    w.close(&[&loose]);
    check_invariants(&w.state);

    assert!(w.state.splits.is_empty());
    assert_eq!(group_id_of(&w, &sole), Some(folder.clone()));
    assert!(w.state.groups[&folder].pinned);
    assert_eq!(w.state.groups[&folder].tab_ids, vec![sole]);
}

#[test]
fn unsplitting_pinned_row_and_unpinned_tab_restores_pin_states() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://home.test/");
    let row = open_bg(&mut w, &win, "https://row.test/");
    let loose = open_bg(&mut w, &win, "https://loose.test/");
    w.set_pin(&row, Some(TabPin::Row));
    let order_before = w.order(&win);

    w.act(Action::DropIntoSplit {
        tab: loose.clone(),
        anchor: row.clone(),
        side: SplitSide::Right,
    });
    assert_eq!(w.state.tabs[&loose].pin, Some(TabPin::Row));
    let split = split_id_of(&w, &row);
    w.act(Action::Unsplit { split });
    check_invariants(&w.state);
    assert_eq!(w.state.tabs[&row].pin, Some(TabPin::Row));
    assert_eq!(w.state.tabs[&loose].pin, None);
    assert_eq!(w.state.tabs[&loose].pinned_url, None);
    assert_eq!(w.order(&win), order_before);

    w.act(Action::DropIntoSplit {
        tab: row.clone(),
        anchor: loose.clone(),
        side: SplitSide::Left,
    });
    assert_eq!(w.state.tabs[&row].pin, None);
    let split = split_id_of(&w, &row);
    w.act(Action::Unsplit { split });
    check_invariants(&w.state);
    assert_eq!(w.state.tabs[&row].pin, Some(TabPin::Row));
    assert_eq!(
        w.state.tabs[&row].pinned_url.as_deref(),
        Some("https://row.test/")
    );
    assert_eq!(w.state.tabs[&loose].pin, None);
    assert_eq!(w.order(&win), order_before);
}

#[test]
fn moving_a_group_to_another_window_does_not_restore_the_old_row_pin() {
    let mut w = World::new();
    let source = w.open();
    let lead = open_bg(&mut w, &source, "https://lead.test/");
    let row = open_bg(&mut w, &source, "https://row.test/");
    w.set_pin(&row, Some(TabPin::Row));
    let group = make_folder(&mut w, &[&lead], "Docs", false, None, None);
    w.act(Action::SplitTabs {
        tabs: vec![lead.clone(), row.clone()],
        orientation: Orientation::Horizontal,
    });
    check_invariants(&w.state);
    let target = w.open();
    w.act(Action::MoveGroupToWindow {
        group: group.clone(),
        window: target.clone(),
    });
    check_invariants(&w.state);
    assert_eq!(w.state.groups[&group].window_id, target);
    assert_eq!(w.state.groups[&group].tab_ids, [lead, row]);
}

#[test]
fn origins_survive_session_reload_before_unsplit() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://home.test/");
    let sole = open_bg(&mut w, &win, "https://docs.test/");
    let loose = open_bg(&mut w, &win, "https://loose.test/");
    let folder = make_folder(
        &mut w,
        &[&sole],
        "Docs",
        true,
        Some(GroupColor::Orange),
        None,
    );

    w.act(Action::DropIntoSplit {
        tab: sole.clone(),
        anchor: loose.clone(),
        side: SplitSide::Left,
    });
    let split = split_id_of(&w, &sole);

    let mut again = World::from_state(reloaded(&w.state, w.now + 1));
    check_invariants(&again.state);

    again.act(Action::Unsplit { split });
    check_invariants(&again.state);
    assert_eq!(group_id_of(&again, &sole), Some(folder.clone()));
    assert_eq!(again.state.groups[&folder].name, "Docs");
    assert_eq!(again.state.groups[&folder].color, Some(GroupColor::Orange));
    assert!(again.state.groups[&folder].pinned);
    assert_eq!(group_id_of(&again, &loose), None);
}

#[test]
fn unpinning_a_group_only_pane_preserves_its_original_folder_and_home() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://home.test/");
    let a = open_bg(&mut w, &win, "https://a.test/");
    let b = open_bg(&mut w, &win, "https://b.test/");
    make_folder(&mut w, &[&a], "Work", true, None, None);
    let reading = make_folder(&mut w, &[&b], "Reading", true, None, None);
    w.act(Action::DropIntoSplit {
        tab: b.clone(),
        anchor: a.clone(),
        side: SplitSide::Right,
    });
    let split = split_id_of(&w, &b);
    assert_eq!(group_id_of(&w, &b), group_id_of(&w, &a));
    assert_eq!(w.state.tabs[&b].pin, None);
    w.set_pin(&b, None);
    w.act(Action::Unsplit { split });
    assert_eq!(group_id_of(&w, &b), Some(reading));
    assert_eq!(
        w.state.tabs[&b].pinned_url.as_deref(),
        Some("https://b.test/")
    );
    check_invariants(&w.state);
}

#[test]
fn explicit_unpin_while_split_overrides_saved_origin() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://home.test/");
    let row = open_bg(&mut w, &win, "https://row.test/");
    let loose = open_bg(&mut w, &win, "https://loose.test/");
    w.set_pin(&row, Some(TabPin::Row));

    w.act(Action::DropIntoSplit {
        tab: loose.clone(),
        anchor: row.clone(),
        side: SplitSide::Right,
    });
    w.act(Action::PinTabs {
        tabs: vec![row.clone()],
        pin: None,
    });
    let split = split_id_of(&w, &row);
    w.act(Action::Unsplit { split });
    check_invariants(&w.state);
    assert_eq!(w.state.tabs[&row].pin, None);
    assert_eq!(w.state.tabs[&loose].pin, None);
}

#[test]
fn moving_pane_to_another_split_preserves_original_folder() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://home.test/");
    let sole = open_bg(&mut w, &win, "https://docs.test/");
    let b = open_bg(&mut w, &win, "https://b.test/");
    let c = open_bg(&mut w, &win, "https://c.test/");
    let folder = make_folder(&mut w, &[&sole], "Docs", true, None, None);

    w.act(Action::DropIntoSplit {
        tab: sole.clone(),
        anchor: b.clone(),
        side: SplitSide::Right,
    });
    w.act(Action::DropIntoSplit {
        tab: sole.clone(),
        anchor: c.clone(),
        side: SplitSide::Right,
    });
    let split = split_id_of(&w, &sole);
    w.act(Action::Unsplit { split });
    check_invariants(&w.state);

    assert_eq!(group_id_of(&w, &sole), Some(folder.clone()));
    assert_eq!(w.state.groups[&folder].tab_ids, vec![sole]);
    assert_eq!(group_id_of(&w, &b), None);
    assert_eq!(group_id_of(&w, &c), None);
}

#[test]
fn put_tab_in_pane_restores_ejected_panes_folder_and_tracks_incoming() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://home.test/");
    let a = open_bg(&mut w, &win, "https://a.test/");
    let b = open_bg(&mut w, &win, "https://b.test/");
    let c = open_bg(&mut w, &win, "https://c.test/");
    let f1 = make_folder(&mut w, &[&a], "F1", true, None, None);
    let f2 = make_folder(&mut w, &[&b], "F2", false, None, None);

    w.act(Action::SplitTabs {
        tabs: vec![a.clone(), b.clone()],
        orientation: Orientation::Horizontal,
    });
    w.act(Action::PutTabInPane {
        pane: b.clone(),
        tab: c.clone(),
    });
    check_invariants(&w.state);
    assert_eq!(group_id_of(&w, &b), Some(f2.clone()));
    assert_eq!(w.state.groups[&f2].tab_ids, vec![b]);
    assert_eq!(group_id_of(&w, &c), Some(f1.clone()));

    let split = split_id_of(&w, &a);
    w.act(Action::Unsplit { split });
    check_invariants(&w.state);
    assert_eq!(group_id_of(&w, &a), Some(f1));
    assert_eq!(group_id_of(&w, &c), None);
}

#[test]
fn multi_window_pinned_folder_survives_split_and_unsplit() {
    let mut w = World::new();
    let w1 = window_at(&mut w, "https://home.test/");
    let sole = open_bg(&mut w, &w1, "https://docs.test/");
    let loose = open_bg(&mut w, &w1, "https://loose.test/");
    let folder = make_folder(&mut w, &[&sole], "Docs", true, None, None);
    let key = w.state.groups[&folder].pin_key().to_owned();
    let w2 = window_at(&mut w, "https://other.test/");
    w.act(Action::FocusWindow { window: w1.clone() });

    w.act(Action::DropIntoSplit {
        tab: sole.clone(),
        anchor: loose,
        side: SplitSide::Left,
    });
    let split = split_id_of(&w, &sole);
    w.act(Action::Unsplit { split });
    check_invariants(&w.state);

    assert_eq!(group_id_of(&w, &sole), Some(folder));
    let mirrored = w
        .state
        .groups
        .values()
        .find(|g| g.window_id == w2 && g.pin_key() == key)
        .expect("pinned folder mirrors back to second window");
    assert!(mirrored.pinned);
    assert_eq!(mirrored.name, "Docs");
    assert_eq!(mirrored.tab_ids.len(), 1);
}

#[test]
fn split_tabs_carries_existing_lead_pane_origin_into_new_split() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://home.test/");
    let a = open_bg(&mut w, &win, "https://a.test/");
    let b = open_bg(&mut w, &win, "https://b.test/");
    let d = open_bg(&mut w, &win, "https://d.test/");
    let folder = make_folder(&mut w, &[&b], "Docs", true, None, None);

    w.act(Action::SplitTabs {
        tabs: vec![a, b.clone()],
        orientation: Orientation::Horizontal,
    });
    w.act(Action::SplitTabs {
        tabs: vec![b.clone(), d],
        orientation: Orientation::Horizontal,
    });
    let split = split_id_of(&w, &b);
    w.act(Action::Unsplit { split });
    check_invariants(&w.state);

    assert_eq!(group_id_of(&w, &b), Some(folder.clone()));
    assert_eq!(w.state.groups[&folder].tab_ids, vec![b]);
}

#[test]
fn tile_anchored_join_preserves_carried_folder_origin() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://home.test/");
    let tile = open_bg(&mut w, &win, "https://tile.test/");
    w.set_pin(&tile, Some(TabPin::TILE));
    let loose = open_bg(&mut w, &win, "https://loose.test/");
    let sole = open_bg(&mut w, &win, "https://sole.test/");
    let folder = make_folder(&mut w, &[&sole], "Docs", true, None, None);

    w.act(Action::DropIntoSplit {
        tab: sole.clone(),
        anchor: loose,
        side: SplitSide::Right,
    });
    w.act(Action::DropIntoSplit {
        tab: sole.clone(),
        anchor: tile,
        side: SplitSide::Right,
    });
    let split = split_id_of(&w, &sole);
    w.act(Action::Unsplit { split });
    check_invariants(&w.state);

    assert_eq!(group_id_of(&w, &sole), Some(folder.clone()));
    assert_eq!(w.state.groups[&folder].tab_ids, vec![sole]);
}

#[test]
fn moving_split_pane_to_another_window_restores_saved_pin_metadata() {
    let mut w = World::new();
    let w1 = window_at(&mut w, "https://home.test/");
    let w2 = window_at(&mut w, "https://other.test/");
    w.act(Action::FocusWindow { window: w1.clone() });
    let a = open_bg(&mut w, &w1, "https://a.test/");
    let b = open_bg(&mut w, &w1, "https://b.test/");
    w.set_pin(&b, Some(TabPin::Row));
    let saved_url = w.state.tabs[&b].pinned_url.clone();

    w.act(Action::SplitTabs {
        tabs: vec![a, b.clone()],
        orientation: Orientation::Horizontal,
    });
    assert_eq!(w.state.tabs[&b].pin, None);

    w.act(Action::MoveTab {
        tab: b.clone(),
        window: w2.clone(),
        index: 0,
    });
    check_invariants(&w.state);

    assert_eq!(w.state.tabs[&b].window_id, w2);
    assert_eq!(w.state.tabs[&b].pin, Some(TabPin::Row));
    assert_eq!(w.state.tabs[&b].pinned_url, saved_url);
}

#[test]
fn three_pane_redock_preserves_moved_panes_folder_origin() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://home.test/");
    let a = open_bg(&mut w, &win, "https://a.test/");
    let b = open_bg(&mut w, &win, "https://b.test/");
    let c = open_bg(&mut w, &win, "https://c.test/");
    let folder = make_folder(&mut w, &[&b], "Docs", true, None, None);

    w.act(Action::SplitTabs {
        tabs: vec![a.clone(), b.clone(), c],
        orientation: Orientation::Horizontal,
    });
    w.act(Action::DropIntoSplit {
        tab: b.clone(),
        anchor: a,
        side: SplitSide::Top,
    });
    let split = split_id_of(&w, &b);
    w.act(Action::Unsplit { split });
    check_invariants(&w.state);

    assert_eq!(group_id_of(&w, &b), Some(folder.clone()));
    assert_eq!(w.state.groups[&folder].tab_ids, vec![b]);
}

#[test]
fn mirrored_split_flip_in_other_window_preserves_local_origins() {
    let mut w = World::new();
    let w1 = window_at(&mut w, "https://home.test/");
    let a = open_bg(&mut w, &w1, "https://a.test/");
    w.set_pin(&a, Some(TabPin::Row));
    let b = open_bg(&mut w, &w1, "https://b.test/");
    let w2 = window_at(&mut w, "https://other.test/");
    w.act(Action::FocusWindow { window: w1.clone() });

    w.act(Action::DropIntoSplit {
        tab: b.clone(),
        anchor: a,
        side: SplitSide::Right,
    });
    let mirrored_split = w
        .state
        .splits
        .values()
        .find(|s| s.window_id == w2)
        .expect("mirrored split in w2")
        .id
        .clone();
    w.act(Action::FlipSplit {
        split: mirrored_split,
    });
    let w1_split = split_id_of(&w, &b);
    w.act(Action::Unsplit { split: w1_split });
    check_invariants(&w.state);

    assert_eq!(w.state.tabs[&b].pin, None);
    assert_eq!(group_id_of(&w, &b), None);
}

fn split_between_pinned_folders(w: &mut World, win: &WindowId) -> (TabId, GroupId) {
    let a = open_bg(w, win, "https://a.test/");
    let b = open_bg(w, win, "https://b.test/");
    make_folder(w, &[&a], "Work", true, None, None);
    let folder = make_folder(w, &[&b], "Docs", true, None, None);
    w.act(Action::SplitTabs {
        tabs: vec![a, b.clone()],
        orientation: Orientation::Horizontal,
    });
    assert!(!w.state.groups.contains_key(&folder));
    (b, folder)
}

#[test]
fn remote_unsplit_restores_the_local_folder_and_mirrors_it_back() {
    let mut w = World::new();
    let w1 = window_at(&mut w, "https://home.test/");
    let (b, folder) = split_between_pinned_folders(&mut w, &w1);
    let w2 = window_at(&mut w, "https://other.test/");
    let remote = w.state.splits.values().find(|s| s.window_id == w2).unwrap();
    assert!(remote.origins.is_empty());
    w.act(Action::Unsplit {
        split: remote.id.clone(),
    });
    check_invariants(&w.state);
    assert!(w.state.splits.is_empty());
    assert_eq!(group_id_of(&w, &b), Some(folder.clone()));
    let mirrored = w
        .state
        .groups
        .values()
        .find(|g| g.window_id == w2 && g.pin_key() == w.state.groups[&folder].pin_key())
        .unwrap();
    assert_eq!(mirrored.tab_ids.len(), 1);
    assert_eq!(
        w.state.tabs[&mirrored.tab_ids[0]].pin_key(),
        w.state.tabs[&b].pin_key()
    );
}

#[test]
fn recreated_subfolder_returns_between_its_siblings_in_a_surviving_parent() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://home.test/");
    let x = open_bg(&mut w, &win, "https://x.test/");
    let b = open_bg(&mut w, &win, "https://b.test/");
    let y = open_bg(&mut w, &win, "https://y.test/");
    let a = open_bg(&mut w, &win, "https://a.test/");
    let root = make_folder(&mut w, &[&x, &b, &y], "Root", true, None, None);
    let child = make_folder(&mut w, &[&b], "Docs", true, None, None);
    let order = w.order(&win);
    assert!(
        order
            .windows(3)
            .any(|ids| ids == [x.clone(), b.clone(), y.clone()])
    );
    w.act(Action::DropIntoSplit {
        tab: b.clone(),
        anchor: a,
        side: SplitSide::Right,
    });
    assert!(w.state.groups.contains_key(&root));
    assert!(!w.state.groups.contains_key(&child));
    w.act(Action::Unsplit {
        split: split_id_of(&w, &b),
    });
    check_invariants(&w.state);
    assert_eq!(group_id_of(&w, &b), Some(child.clone()));
    assert_eq!(w.state.groups[&child].parent_id, Some(root));
    assert_eq!(w.order(&win), order);
}

#[test]
fn editing_a_split_panes_pinned_url_survives_unsplit() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://home.test/");
    let (b, folder) = split_between_pinned_folders(&mut w, &win);
    let edited = "https://edited.test/";
    w.act(Action::SetPinnedUrl {
        tab: b.clone(),
        url: Some(edited.into()),
    });
    let split = split_id_of(&w, &b);
    assert_eq!(
        w.state.splits[&split].origins[&b].pinned_url.as_deref(),
        Some(edited)
    );
    w.act(Action::Unsplit { split });
    check_invariants(&w.state);
    assert_eq!(group_id_of(&w, &b), Some(folder));
    assert_eq!(w.state.tabs[&b].pinned_url.as_deref(), Some(edited));
}

#[test]
fn remote_pin_edit_and_unsplit_reach_the_origin_with_another_mirror_open() {
    let mut w = World::new();
    let w1 = window_at(&mut w, "https://home.test/");
    let (b, folder) = split_between_pinned_folders(&mut w, &w1);
    let other = window_at(&mut w, "https://other.test/");
    let editor = window_at(&mut w, "https://editor.test/");
    let copy = w
        .order(&editor)
        .into_iter()
        .find(|t| w.state.tabs[t].pin_key() == w.state.tabs[&b].pin_key())
        .unwrap();
    let edited = "https://edited.test/";
    w.act(Action::SetPinnedUrl {
        tab: copy.clone(),
        url: Some(edited.into()),
    });
    w.act(Action::Unsplit {
        split: split_id_of(&w, &copy),
    });
    check_invariants(&w.state);
    assert_eq!(group_id_of(&w, &b), Some(folder.clone()));
    for window in [w1, other, editor] {
        let docs = w
            .state
            .groups
            .values()
            .find(|g| g.window_id == window && g.pin_key() == w.state.groups[&folder].pin_key())
            .unwrap();
        assert_eq!(
            w.state.tabs[&docs.tab_ids[0]].pinned_url.as_deref(),
            Some(edited)
        );
    }
}

#[test]
fn unsplitting_a_tab_pulled_from_down_the_list_returns_it_to_its_place() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://home.test/");
    let a = open_bg(&mut w, &win, "https://a.test/");
    let b = open_bg(&mut w, &win, "https://b.test/");
    let c = open_bg(&mut w, &win, "https://c.test/");
    let order_before = w.order(&win);

    w.act(Action::SplitTabs {
        tabs: vec![a.clone(), c],
        orientation: Orientation::Horizontal,
    });
    let split = split_id_of(&w, &a);
    assert_ne!(w.order(&win), order_before);
    w.act(Action::Unsplit { split });
    check_invariants(&w.state);
    assert_eq!(w.order(&win), order_before);
    assert!(w.state.split_of(b.as_str()).is_none());
}

#[test]
fn unsplitting_two_tabs_of_an_auto_ungrouping_group_keeps_the_group() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://home.test/");
    let a = open_bg(&mut w, &win, "https://a.test/");
    let b = open_bg(&mut w, &win, "https://b.test/");
    let group = make_folder(&mut w, &[&a, &b], "Pair", false, None, None);
    w.act(Action::UpdateGroup {
        group: group.clone(),
        patch: GroupPatch {
            auto_ungroup: Some(true),
            ..GroupPatch::default()
        },
    });
    let order_before = w.order(&win);

    w.act(Action::SplitTabs {
        tabs: vec![a.clone(), b.clone()],
        orientation: Orientation::Horizontal,
    });
    let split = split_id_of(&w, &a);
    w.act(Action::Unsplit { split });
    check_invariants(&w.state);
    assert_eq!(group_id_of(&w, &a), Some(group.clone()));
    assert_eq!(group_id_of(&w, &b), Some(group));
    assert_eq!(w.order(&win), order_before);
}
