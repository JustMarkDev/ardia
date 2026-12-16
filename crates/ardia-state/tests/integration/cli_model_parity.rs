use crate::common::{World, check_invariants};
use ardia_state::actions::Action;
use ardia_state::model::PageKind;

#[test]
fn navigating_leaves_loading_to_the_engine() {
    let mut w = World::new();
    let win = w.open();
    let tab = w.open_tab(&win, "https://a.test/");
    w.act(Action::Navigate {
        tab: tab.clone(),
        input: "https://b.test/".into(),
    });
    let t = &w.state.tabs[&tab];
    assert_eq!(t.live.navigation.as_deref(), Some("https://b.test/"));
    assert!(!t.live.loading);
}

#[test]
fn a_duplicated_tab_adopts_its_page_until_it_loses_it() {
    let mut w = World::new();
    let win = w.open();
    let tab = w.open_tab(&win, "https://a.test/");
    let copy = w
        .act(Action::DuplicateTab {
            tab: tab.clone(),
            background: false,
        })
        .tab
        .expect("a copy");
    assert_eq!(w.state.tabs[&copy].page.kind, PageKind::Adopted);
    assert_eq!(
        w.state.tabs[&copy].page.navigation(),
        Some("https://a.test/"),
        "the copy keeps the address its source asked for"
    );
    assert!(w.state.tabs[&copy].page.has_page());
    w.act(Action::Navigate {
        tab: copy.clone(),
        input: "https://b.test/".into(),
    });
    assert_eq!(
        w.state.tabs[&copy].page.kind,
        PageKind::Adopted,
        "navigating keeps the adopted page"
    );
    w.act(Action::ActivateTab { tab });
    w.act(Action::SleepTabs {
        tabs: vec![copy.clone()],
    });
    assert_eq!(w.state.tabs[&copy].page.kind, PageKind::Asleep);
    check_invariants(&w.state);
}

#[test]
fn a_copy_of_a_grouped_tab_stays_beside_it_in_its_group() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "https://a.test/");
    let b = w.open_tab(&win, "https://b.test/");
    w.act(Action::CreateGroup {
        tabs: vec![a.clone(), b.clone()],
        name: "Work".into(),
    });
    w.act(Action::ActivateTab { tab: a.clone() });
    let copy = w
        .act(Action::DuplicateTab {
            tab: a.clone(),
            background: true,
        })
        .tab
        .expect("a copy");
    let order = w.order(&win);
    let at = |t: &ardia_state::TabId| order.iter().position(|id| id == t).expect("listed");
    assert_eq!(at(&copy), at(&a) + 1);
    assert_eq!(at(&b), at(&copy) + 1);
    let group = w.state.group_of(a.as_str()).expect("the group");
    assert_eq!(group.tab_ids, vec![a.clone(), copy, b]);
    assert_eq!(w.active(&win), a);
    check_invariants(&w.state);
}

#[test]
fn a_pinned_tab_unloaded_from_a_pinned_group_is_listed_without_its_group() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "https://a.test/");
    let b = w.open_tab(&win, "https://b.test/");
    w.act(Action::GroupTabs {
        tabs: vec![a.clone(), b.clone()],
        name: "Pinned".into(),
        pinned: true,
    });
    w.act(Action::ActivateTab { tab: a });
    w.act(Action::CloseTabs {
        tabs: vec![b.clone()],
        last_closes_window: false,
    });
    let entry = w
        .state
        .closed
        .tabs
        .iter()
        .rev()
        .find(|c| c.tab_id.as_ref() == Some(&b))
        .expect("the unloaded page is listed");
    assert!(entry.pinned_tile);
    assert!(entry.group.is_none());
    assert!(entry.parents.is_empty());
}
