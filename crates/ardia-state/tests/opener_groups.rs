mod common;

use ardia_state::actions::{Action, GroupPatch};
use ardia_state::model::{Orientation, TabPin};
use ardia_state::settings::SettingsPatch;
use ardia_state::splits::SplitSide;
use ardia_state::{GroupId, TabId, WindowId};
use common::{World, check_invariants};

fn cmd_click_groups(w: &mut World) {
    w.act(Action::UpdateSettings {
        patch: SettingsPatch::new().set("cmdClickCreatesTabGroup", true),
        from_sync: false,
    });
}

#[test]
fn a_background_link_groups_with_its_opener_only_when_asked() {
    let mut w = World::new();
    let window = w.open();
    let opener = w.open_tab(&window, "https://a.example");
    let plain = w.open_child(&window, &opener, "https://b.example", true);
    assert!(w.state.group_of(plain.as_str()).is_none());
    cmd_click_groups(&mut w);
    let grouped = w.open_child(&window, &opener, "https://c.example", true);
    let group = w.state.group_of(grouped.as_str()).expect("grouped").clone();
    assert!(group.tab_ids.contains(&opener));
    assert!(group.auto_ungroup);
    let loner = w.open_tab(&window, "https://e.example");
    let foreground = w.open_child(&window, &loner, "https://d.example", false);
    assert!(
        w.state.group_of(foreground.as_str()).is_none(),
        "a link opened in front never starts a group"
    );
}

#[test]
fn a_link_from_a_grouped_tab_joins_its_group_even_in_front() {
    let mut w = World::new();
    let window = w.open();
    let opener = w.open_tab(&window, "https://a.example");
    let sibling = w.open_tab(&window, "https://b.example");
    let group = w
        .act(Action::CreateGroup {
            tabs: vec![opener.clone(), sibling],
            name: "Work".into(),
        })
        .group
        .expect("group");
    let child = w.open_child(&window, &opener, "https://c.example", false);
    assert_eq!(
        w.state.group_of(child.as_str()).map(|g| g.id.clone()),
        Some(group)
    );
}

#[test]
fn a_pinned_opener_gathers_its_background_links_into_one_group() {
    let mut w = World::new();
    let window = w.open();
    let pinned = w.open_tab(&window, "https://mail.example");
    w.act(Action::SetPin {
        tab: pinned.clone(),
        pin: Some(TabPin::Row),
    });
    let ignored = w.open_child(&window, &pinned, "https://a.example", true);
    assert!(w.state.group_of(ignored.as_str()).is_none());
    cmd_click_groups(&mut w);
    let first = w.open_child(&window, &pinned, "https://b.example", true);
    let gathered = w.state.group_of(first.as_str()).expect("gathered").clone();
    assert_eq!(gathered.pinned_opener_id.as_ref(), Some(&pinned));
    assert!(!gathered.tab_ids.contains(&pinned));
    let second = w.open_child(&window, &pinned, "https://c.example", false);
    assert_eq!(
        w.state.group_of(second.as_str()).map(|g| g.id.clone()),
        Some(gathered.id.clone())
    );
}

fn self_dissolving_group(w: &mut World, tabs: &[&TabId]) -> GroupId {
    let group = w
        .act(Action::CreateGroup {
            tabs: tabs.iter().map(|t| (*t).clone()).collect(),
            name: "Standup".into(),
        })
        .group
        .expect("group");
    w.act(Action::UpdateGroup {
        group: group.clone(),
        patch: GroupPatch {
            auto_ungroup: Some(true),
            ..GroupPatch::default()
        },
    });
    group
}

fn call_and_duplicate(w: &mut World) -> (WindowId, TabId, TabId, GroupId) {
    let window = w.open();
    let call = w.open_tab(&window, "https://meet.google.com/abc-defg-hij");
    let duplicate = w.open_tab(&window, "https://meet.google.com/abc-defg-hij");
    let group = self_dissolving_group(w, &[&call, &duplicate]);
    (window, call, duplicate, group)
}

#[test]
fn a_pinned_self_dissolving_group_keeps_its_last_tab_when_one_moves_away() {
    let mut w = World::new();
    let (_, call, duplicate, group) = call_and_duplicate(&mut w);
    w.act(Action::UpdateGroup {
        group: group.clone(),
        patch: GroupPatch {
            pinned: Some(true),
            ..GroupPatch::default()
        },
    });
    let elsewhere = w.open();
    w.act(Action::MoveTab {
        tab: duplicate.clone(),
        window: elsewhere,
        index: 0,
    });
    check_invariants(&w.state);
    let kept = w
        .state
        .groups
        .get(&group)
        .expect("a pinned group is never dissolved under its last tab");
    assert!(kept.pinned);
    assert_eq!(kept.tab_ids, vec![call]);
    assert!(w.state.group_of(duplicate.as_str()).is_none());
}

#[test]
fn reopening_a_tab_from_a_dissolved_self_dissolving_group_leaves_it_ungrouped() {
    let mut w = World::new();
    let (window, call, duplicate, group) = call_and_duplicate(&mut w);
    w.close(&[&duplicate]);
    assert!(!w.state.groups.contains_key(&group));
    let reopened = w
        .act(Action::ReopenClosed {
            window: Some(window),
        })
        .tab
        .expect("reopened");
    check_invariants(&w.state);
    assert!(w.state.group_of(reopened.as_str()).is_none());
    assert!(w.state.group_of(call.as_str()).is_none());
    assert!(w.state.groups.is_empty());
}

#[test]
fn unsplitting_a_tab_from_a_dissolved_self_dissolving_group_leaves_it_ungrouped() {
    let mut w = World::new();
    let (window, call, duplicate, group) = call_and_duplicate(&mut w);
    let loose = w.open_tab(&window, "https://notes.example");
    w.act(Action::DropIntoSplit {
        tab: duplicate.clone(),
        anchor: loose.clone(),
        side: SplitSide::Right,
    });
    assert!(!w.state.groups.contains_key(&group));
    let split = w
        .state
        .split_of(duplicate.as_str())
        .expect("split")
        .id
        .clone();
    w.act(Action::Unsplit { split });
    check_invariants(&w.state);
    assert!(w.state.group_of(duplicate.as_str()).is_none());
    assert!(w.state.group_of(call.as_str()).is_none());
    assert!(w.state.group_of(loose.as_str()).is_none());
    assert!(w.state.groups.is_empty());
}

fn set_pinned(w: &mut World, group: &GroupId, pinned: bool) {
    w.act(Action::UpdateGroup {
        group: group.clone(),
        patch: GroupPatch {
            pinned: Some(pinned),
            ..GroupPatch::default()
        },
    });
}

fn no_lone_self_dissolving_group(w: &World) {
    for g in w.state.groups.values() {
        assert!(
            !(g.dissolves_when_alone() && g.tab_ids.len() < 2),
            "{:?} is left as a lone self-dissolving group",
            g.id
        );
    }
}

#[test]
fn unsplitting_both_members_of_a_self_dissolving_group_restores_it() {
    let mut w = World::new();
    let (window, call, duplicate, _) = call_and_duplicate(&mut w);
    let loose = w.open_tab(&window, "https://notes.example");
    let split = w
        .act(Action::SplitTabs {
            tabs: vec![loose.clone(), call.clone(), duplicate.clone()],
            orientation: Orientation::Horizontal,
        })
        .split
        .expect("split");
    assert!(w.state.group_of(call.as_str()).is_none());
    w.act(Action::Unsplit { split });
    check_invariants(&w.state);
    let restored = w.state.group_of(call.as_str()).expect("regrouped").clone();
    assert!(restored.auto_ungroup);
    assert_eq!(restored.tab_ids.len(), 2);
    assert!(restored.tab_ids.contains(&duplicate));
    assert!(w.state.group_of(loose.as_str()).is_none());
}

#[test]
fn unsplitting_into_an_unpinned_parent_never_rebuilds_a_lone_self_dissolving_child() {
    let mut w = World::new();
    let window = w.open();
    let agenda = w.open_tab(&window, "https://docs.example/agenda");
    let call = w.open_tab(&window, "https://meet.google.com/abc-defg-hij");
    let duplicate = w.open_tab(&window, "https://meet.google.com/abc-defg-hij");
    let parent = w
        .act(Action::CreateGroup {
            tabs: vec![agenda, call.clone(), duplicate.clone()],
            name: "Meetings".into(),
        })
        .group
        .expect("parent");
    let child = self_dissolving_group(&mut w, &[&call, &duplicate]);
    assert_eq!(w.state.groups[&child].parent_id.as_ref(), Some(&parent));
    set_pinned(&mut w, &parent, true);
    let loose = w.open_tab(&window, "https://notes.example");
    w.act(Action::DropIntoSplit {
        tab: call.clone(),
        anchor: loose,
        side: SplitSide::Right,
    });
    set_pinned(&mut w, &parent, false);
    let split = w.state.split_of(call.as_str()).expect("split").id.clone();
    w.act(Action::Unsplit { split });
    check_invariants(&w.state);
    no_lone_self_dissolving_group(&w);
    assert_eq!(
        w.state.group_of(call.as_str()).map(|g| g.id.clone()),
        Some(parent)
    );
}

#[test]
fn unpinning_a_self_dissolving_group_left_with_one_tab_dissolves_it() {
    let mut w = World::new();
    let (_, call, duplicate, group) = call_and_duplicate(&mut w);
    set_pinned(&mut w, &group, true);
    let elsewhere = w.open();
    w.act(Action::MoveTab {
        tab: duplicate,
        window: elsewhere,
        index: 0,
    });
    assert!(w.state.groups.contains_key(&group));
    set_pinned(&mut w, &group, false);
    check_invariants(&w.state);
    assert!(!w.state.groups.contains_key(&group));
    assert!(w.state.group_of(call.as_str()).is_none());
}

fn drag_unpinned(w: &mut World, group: &GroupId) {
    w.act(Action::MoveGroup {
        group: group.clone(),
        before: None,
        pinned: false,
        parent: None,
    });
}

#[test]
fn dragging_a_lone_pinned_self_dissolving_group_into_unpinned_tabs_dissolves_it() {
    let mut w = World::new();
    let (_, call, duplicate, group) = call_and_duplicate(&mut w);
    set_pinned(&mut w, &group, true);
    let elsewhere = w.open();
    w.act(Action::MoveTab {
        tab: duplicate,
        window: elsewhere,
        index: 0,
    });
    assert!(w.state.groups.contains_key(&group));
    drag_unpinned(&mut w, &group);
    check_invariants(&w.state);
    assert!(!w.state.groups.contains_key(&group));
    assert!(w.state.group_of(call.as_str()).is_none());
}

#[test]
fn dragging_a_pinned_group_into_unpinned_tabs_dissolves_its_lone_self_dissolving_child() {
    let mut w = World::new();
    let window = w.open();
    let agenda = w.open_tab(&window, "https://docs.example/agenda");
    let call = w.open_tab(&window, "https://meet.google.com/abc-defg-hij");
    let duplicate = w.open_tab(&window, "https://meet.google.com/abc-defg-hij");
    let parent = w
        .act(Action::CreateGroup {
            tabs: vec![agenda, call.clone(), duplicate.clone()],
            name: "Meetings".into(),
        })
        .group
        .expect("parent");
    let child = self_dissolving_group(&mut w, &[&call, &duplicate]);
    set_pinned(&mut w, &parent, true);
    let elsewhere = w.open();
    w.act(Action::MoveTab {
        tab: duplicate,
        window: elsewhere,
        index: 0,
    });
    assert!(w.state.groups.contains_key(&child));
    drag_unpinned(&mut w, &parent);
    check_invariants(&w.state);
    no_lone_self_dissolving_group(&w);
    assert!(!w.state.groups.contains_key(&child));
    assert_eq!(
        w.state.group_of(call.as_str()).map(|g| g.id.clone()),
        Some(parent)
    );
}
