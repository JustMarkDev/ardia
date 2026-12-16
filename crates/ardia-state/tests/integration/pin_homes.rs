use crate::common::{World, check_invariants};
use ardia_state::actions::{Action, PageUpdate};
use ardia_state::model::TabPin;

#[test]
fn every_pinned_group_member_keeps_a_home_and_loses_it_on_leaving() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "https://a.com/");
    let b = w.open_tab(&win, "https://b.com/");
    let g = w
        .act(Action::GroupTabs {
            tabs: vec![a.clone(), b.clone()],
            name: "G".into(),
            pinned: true,
        })
        .group
        .expect("a group");
    assert!(w.state.groups[&g].pinned);
    assert_eq!(
        w.state.tabs[&a].pinned_url.as_deref(),
        Some("https://a.com/")
    );
    w.act(Action::UpdatePage {
        tab: a.clone(),
        update: PageUpdate {
            url: Some("https://a.com/away".into()),
            ..PageUpdate::default()
        },
    });
    assert_eq!(
        w.state.tabs[&a].pinned_url.as_deref(),
        Some("https://a.com/")
    );
    w.act(Action::RemoveFromGroups {
        tabs: vec![a.clone()],
    });
    assert!(w.state.tabs[&a].pinned_url.is_none());
    assert_eq!(
        w.state.tabs[&b].pinned_url.as_deref(),
        Some("https://b.com/")
    );
    check_invariants(&w.state);
}

#[test]
fn unpinning_a_tab_clears_its_home_and_pinning_sets_it() {
    let mut w = World::new();
    let win = w.open();
    let t = w.open_tab(&win, "https://c.com/");
    assert!(w.state.tabs[&t].pinned_url.is_none());
    w.act(Action::SetPin {
        tab: t.clone(),
        pin: Some(TabPin::Row),
    });
    assert_eq!(
        w.state.tabs[&t].pinned_url.as_deref(),
        Some("https://c.com/")
    );
    w.act(Action::SetPin {
        tab: t.clone(),
        pin: None,
    });
    assert!(w.state.tabs[&t].pinned_url.is_none());
    check_invariants(&w.state);
}

#[test]
fn a_live_folder_tab_leaves_its_folder_once_pinned() {
    let mut w = World::new();
    let win = w.open();
    let t = w.open_tab(&win, "https://d.com/");
    w.act(Action::SetTabLiveItem {
        tab: t.clone(),
        live_item: Some(ardia_state::model::LiveItem {
            folder_id: "f".into(),
            item_id: "i".into(),
            completed: false,
        }),
        home: None,
    });
    assert!(w.state.tabs[&t].live_item.is_some());
    assert!(w.state.tabs[&t].pinned_url.is_none());
    w.act(Action::SetPin {
        tab: t.clone(),
        pin: Some(TabPin::Row),
    });
    assert!(w.state.tabs[&t].live_item.is_none());
    assert_eq!(
        w.state.tabs[&t].pinned_url.as_deref(),
        Some("https://d.com/")
    );
    check_invariants(&w.state);
}
