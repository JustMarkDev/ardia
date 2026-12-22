use crate::common::{World, check_invariants};
use ardia_state::actions::Action;
use ardia_state::model::PageKind;
use ardia_state::tab_share::{open_tabs_by_use, shared_view, tabs_handed_over};
use ardia_state::windows::WindowKind;
use ardia_state::{GroupId, TabId, WindowId};

fn listed(w: &World, win: &WindowId) -> Vec<String> {
    w.order(win)
        .iter()
        .map(|id| &w.state.tabs[id])
        .filter(|t| t.pin.is_none() && !t.url.is_empty())
        .map(|t| t.url.clone())
        .collect()
}

fn copy_of(w: &World, win: &WindowId, url: &str) -> Option<TabId> {
    w.order(win)
        .into_iter()
        .find(|id| w.state.tabs[id].url == url)
}

#[test]
fn a_tab_opened_in_one_window_is_listed_in_every_window() {
    let mut w = World::new();
    let a = w.open();
    let b = w.open();
    w.set_setting("shareTabsAcrossWindows", true);
    let page = w.open_tab(&a, "page.com");
    assert_eq!(listed(&w, &b), ["https://page.com"]);
    let copy = copy_of(&w, &b, "https://page.com").unwrap();
    assert_ne!(copy, page);
    assert_eq!(
        w.state.tabs[&copy].page.kind,
        PageKind::Frozen {
            holder: page.clone()
        },
        "the copy shows the page the other window holds"
    );
    assert_eq!(w.state.tabs[&copy].pin_key(), page.as_str());
    w.close(&[&page]);
    assert!(listed(&w, &b).is_empty(), "closing it closes it everywhere");
    check_invariants(&w.state);
}

#[test]
fn without_sharing_each_window_keeps_its_own_tabs() {
    let mut w = World::new();
    let a = w.open();
    let b = w.open();
    w.open_tab(&a, "page.com");
    assert!(listed(&w, &b).is_empty());
    check_invariants(&w.state);
}

#[test]
fn turning_sharing_on_merges_the_lists_and_off_keeps_one_of_each() {
    let mut w = World::new();
    let a = w.open();
    let b = w.open();
    w.open_tab(&a, "one.com");
    w.open_tab(&b, "two.com");
    w.set_setting("shareTabsAcrossWindows", true);
    assert_eq!(listed(&w, &a), ["https://one.com", "https://two.com"]);
    assert_eq!(listed(&w, &b), ["https://one.com", "https://two.com"]);
    w.set_setting("shareTabsAcrossWindows", false);
    let total = listed(&w, &a).len() + listed(&w, &b).len();
    assert_eq!(total, 2, "each shared tab survives once");
    assert!(
        w.state
            .tabs
            .values()
            .all(|t| t.pin_key.is_none() && !matches!(t.page.kind, PageKind::Frozen { .. }))
    );
    check_invariants(&w.state);
}

#[test]
fn closing_a_window_hands_its_tabs_to_the_next_window() {
    for on in [true, false] {
        let mut w = World::new();
        let a = w.open();
        let page = w.open_tab(&a, "page.com");
        let work = w
            .act(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .profile
            .unwrap();
        let b = w
            .act(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: Some(work),
                url: None,
                frame: None,
            })
            .window
            .unwrap();
        w.set_setting("shareTabsAcrossWindows", on);
        assert_eq!(tabs_handed_over(&w.state, &a).len(), usize::from(on));
        w.act(Action::CloseWindow { window: a.clone() });
        assert!(!w.state.windows.contains_key(&a));
        assert_eq!(
            w.state.tabs.get(&page).map(|t| t.window_id.clone()),
            on.then(|| b.clone()),
            "the heir window takes the tab only when tabs are shared"
        );
        check_invariants(&w.state);
    }
}

#[test]
fn search_and_start_rows_list_a_shared_tab_once() {
    let mut w = World::new();
    let a = w.open();
    let b = w.open();
    w.set_setting("shareTabsAcrossWindows", true);
    let page = w.open_tab(&a, "page.com");
    let profile = w.state.windows[&b].profile_id.clone();
    let rows: Vec<String> = open_tabs_by_use(&w.state, &profile, &b)
        .into_iter()
        .filter(|(t, _)| !t.url.is_empty())
        .map(|(t, _)| t.url.clone())
        .collect();
    assert_eq!(rows, ["https://page.com"]);
    let view = shared_view(&w.state, &b).unwrap();
    let copy = copy_of(&w, &b, "https://page.com").unwrap();
    assert!(view.elsewhere(&w.state.tabs[&page]));
    assert!(!view.elsewhere(&w.state.tabs[&copy]));
    assert_eq!(
        view.last_used(&w.state.tabs[&copy]),
        w.state.tabs[&page]
            .last_active_at
            .max(w.state.tabs[&copy].last_active_at)
    );
}

#[test]
fn splitting_a_shared_copy_pulls_the_live_page_into_the_split() {
    let mut w = World::new();
    let a = w.open();
    let b = w.open();
    w.set_setting("shareTabsAcrossWindows", true);
    let page = w.open_tab(&a, "page.com");
    let other = w.open_tab(&b, "other.com");
    let copy = copy_of(&w, &b, "https://page.com").unwrap();
    assert!(w.state.tabs[&page].page.has_page());
    let split = w
        .act(Action::SplitTabs {
            tabs: vec![copy.clone(), other],
            orientation: ardia_state::model::Orientation::Horizontal,
        })
        .split
        .unwrap();
    let panes = w.state.splits[&split].tab_ids();
    assert!(panes.contains(&page), "{panes:?}");
    assert!(!panes.contains(&copy));
    assert!(!w.state.tabs.contains_key(&copy), "the copy is gone");
    assert_eq!(w.state.tabs[&page].window_id, b);
    assert!(w.state.tabs[&page].page.has_page());
    check_invariants(&w.state);
}

#[test]
fn clearing_a_window_keeps_the_shared_copy_of_a_tab_that_plays_sound_in_another_window() {
    let mut w = World::new();
    let a = w.open();
    let song = w.open_tab(&a, "https://music.com/");
    w.open_tab(&a, "https://other.com/");
    w.set_setting("shareTabsAcrossWindows", true);
    let b = w.open();
    let copy = w
        .order(&b)
        .into_iter()
        .find(|t| w.state.tabs[t].pin_key() == song.as_str() && *t != song)
        .expect("the second window lists a copy of the tab");
    assert_eq!(
        w.state.tabs[&copy].page.kind,
        PageKind::Frozen {
            holder: song.clone()
        }
    );
    w.act(Action::UpdatePage {
        tab: song.clone(),
        update: ardia_state::actions::PageUpdate {
            audible: Some(true),
            ..Default::default()
        },
    });
    w.act(Action::ClearUnpinned { window: b });
    assert!(
        w.state.tabs.contains_key(&copy),
        "the playing tab's copy isn't cleared"
    );
    assert!(w.state.tabs.contains_key(&song));
    check_invariants(&w.state);
}

#[test]
fn shared_unpinned_tab_page_updates_propagate_to_frozen_mirror() {
    let mut w = World::new();
    let a = w.open();
    let b = w.open();
    w.set_setting("shareTabsAcrossWindows", true);
    let page = w.open_tab(&a, "page.com");
    let copy = copy_of(&w, &b, "https://page.com").expect("frozen mirror in window 2");
    assert_eq!(
        w.state.tabs[&copy].page.kind,
        PageKind::Frozen {
            holder: page.clone()
        }
    );
    w.act(Action::UpdatePage {
        tab: page.clone(),
        update: ardia_state::actions::PageUpdate {
            title: Some("New Page Title".into()),
            favicon: Some(Some("https://page.com/icon.png".into())),
            security: Some(ardia_state::tabs::SecurityState::Secure),
            ..Default::default()
        },
    });
    for tab_id in [&page, &copy] {
        let tab = &w.state.tabs[tab_id];
        assert_eq!(tab.title, "New Page Title");
        assert_eq!(tab.favicon.as_deref(), Some("https://page.com/icon.png"));
        assert_eq!(tab.live.security, ardia_state::tabs::SecurityState::Secure);
    }
    check_invariants(&w.state);
}

fn shared_windows(w: &mut World) -> (WindowId, WindowId, TabId) {
    let a = w.open();
    let b = w.open();
    w.set_setting("shareTabsAcrossWindows", true);
    let page = w.open_tab(&a, "page.com");
    (a, b, page)
}

fn assert_kept_once(w: &World, windows: &[&WindowId], page: &TabId, why: &str) {
    for win in windows {
        assert_eq!(
            listed(w, win),
            ["https://page.com"],
            "{why}: {win} lists the tab once"
        );
    }
    assert!(
        w.state.tabs.get(page).is_some_and(|t| t.page.has_page()),
        "{why}: the live page is kept"
    );
    let holders = w
        .state
        .tabs
        .values()
        .filter(|t| t.url == "https://page.com" && t.page.has_page())
        .count();
    assert_eq!(holders, 1, "{why}: one tab holds the page");
    check_invariants(&w.state);
}

#[test]
fn moving_a_shared_tab_into_a_window_that_lists_its_copy_keeps_it_at_every_index() {
    for index in 0..=4 {
        let mut w = World::new();
        let (a, b, page) = shared_windows(&mut w);
        w.act(Action::MoveTab {
            tab: page.clone(),
            window: b.clone(),
            index,
        });
        assert_kept_once(&w, &[&a, &b], &page, &format!("MoveTab at {index}"));
    }
}

#[test]
fn moving_a_shared_tab_with_move_tabs_keeps_it_wherever_it_lands() {
    for before in [None, Some(0), Some(1)] {
        let mut w = World::new();
        let (a, b, page) = shared_windows(&mut w);
        let before_tab = before.map(|i| w.order(&b)[i].clone());
        w.act(Action::MoveTabs {
            tabs: vec![page.clone()],
            window: b.clone(),
            before: before_tab,
        });
        assert_kept_once(&w, &[&a, &b], &page, &format!("MoveTabs before {before:?}"));
    }
}

#[test]
fn moving_a_shared_tab_into_a_freshly_opened_window_keeps_it_in_every_window() {
    let mut w = World::new();
    let (a, b, page) = shared_windows(&mut w);
    let fresh = w.open();
    w.act(Action::MoveTabs {
        tabs: vec![page.clone()],
        window: fresh.clone(),
        before: None,
    });
    assert_kept_once(&w, &[&a, &b, &fresh], &page, "a fresh window");
}

#[test]
fn moving_a_shared_copy_into_the_window_that_holds_its_page_keeps_the_page() {
    for index in 0..=4 {
        let mut w = World::new();
        let (a, b, page) = shared_windows(&mut w);
        let copy = copy_of(&w, &b, "https://page.com").expect("a copy in the second window");
        assert_ne!(copy, page);
        w.act(Action::MoveTab {
            tab: copy,
            window: a.clone(),
            index,
        });
        assert_kept_once(&w, &[&a, &b], &page, &format!("copy moved at {index}"));
    }
}

#[test]
fn a_shared_tab_moved_among_other_listed_tabs_lands_where_it_was_dropped() {
    for index in 0..=5 {
        let mut w = World::new();
        let (a, b, page) = shared_windows(&mut w);
        w.open_tab(&b, "other.com");
        w.open_tab(&b, "third.com");
        let copy = copy_of(&w, &b, "https://page.com").expect("a copy in the second window");
        let mut expected = w.order(&b);
        expected.insert(index.min(expected.len()), page.clone());
        expected.retain(|t| *t != copy);
        let expected: Vec<String> = expected
            .iter()
            .map(|id| &w.state.tabs[id])
            .filter(|t| !t.url.is_empty())
            .map(|t| t.url.clone())
            .collect();
        w.act(Action::MoveTab {
            tab: page.clone(),
            window: b.clone(),
            index,
        });
        assert_eq!(
            listed(&w, &b),
            expected,
            "{index}: the tab lands where dropped"
        );
        assert_eq!(listed(&w, &a), expected, "{index}: the other window agrees");
        assert!(w.state.tabs[&page].page.has_page(), "{index}: page kept");
        assert_eq!(w.state.tabs[&page].window_id, b);
        check_invariants(&w.state);
    }
}

#[test]
fn moving_two_shared_tabs_together_keeps_both() {
    let mut w = World::new();
    let (a, b, page) = shared_windows(&mut w);
    let second = w.open_tab(&a, "second.com");
    w.act(Action::MoveTabs {
        tabs: vec![page.clone(), second.clone()],
        window: b.clone(),
        before: None,
    });
    for win in [&a, &b] {
        let mut urls = listed(&w, win);
        urls.sort();
        assert_eq!(urls, ["https://page.com", "https://second.com"], "{win}");
    }
    for tab in [&page, &second] {
        assert!(w.state.tabs[tab].page.has_page(), "{tab} keeps its page");
    }
    check_invariants(&w.state);
}

struct Folders {
    outer: GroupId,
    inner: GroupId,
    outer_copy: GroupId,
    inner_copy: GroupId,
    blank: TabId,
}

fn folders_in_two_windows(w: &mut World) -> Folders {
    let a = w.open();
    w.set_setting("shareTabsAcrossWindows", true);
    let outer_page = w.open_tab(&a, "outer.com");
    let inner_page = w.open_tab(&a, "inner.com");
    let blank = w
        .act(Action::NewTab {
            window: a.clone(),
            tab: ardia_state::actions::NewTab::default(),
        })
        .tab
        .expect("a New Tab");
    let outer = w
        .act(Action::CreateGroup {
            tabs: vec![outer_page],
            name: "Outer".into(),
        })
        .group
        .expect("the outer folder");
    let inner = w
        .act(Action::CreateGroup {
            tabs: vec![inner_page, blank.clone()],
            name: "Inner".into(),
        })
        .group
        .expect("the inner folder");
    let b = w.open();
    let copy_group = |w: &World, page: &str| {
        let copy = copy_of(w, &b, page).expect("a copy in the second window");
        w.state
            .group_of(copy.as_str())
            .expect("a folder copy")
            .id
            .clone()
    };
    let outer_copy = copy_group(w, "https://outer.com");
    let inner_copy = copy_group(w, "https://inner.com");
    Folders {
        outer,
        inner,
        outer_copy,
        inner_copy,
        blank,
    }
}

fn move_folder(w: &mut World, group: &GroupId, parent: Option<&GroupId>) {
    w.act(Action::MoveGroup {
        group: group.clone(),
        before: None,
        pinned: false,
        parent: parent.cloned(),
    });
}

#[test]
fn a_folder_nested_in_another_window_brings_its_new_tab_into_the_outer_folder() {
    let mut w = World::new();
    let f = folders_in_two_windows(&mut w);
    move_folder(&mut w, &f.inner_copy, Some(&f.outer_copy));
    check_invariants(&w.state);
    assert_eq!(w.state.groups[&f.inner].parent_id.as_ref(), Some(&f.outer));
    assert!(w.state.groups[&f.outer].tab_ids.contains(&f.blank));
    w.act(Action::CloseGroup { group: f.outer });
    assert!(
        w.state.tab(f.blank.as_str()).is_none(),
        "the New Tab closes with its folders"
    );
    assert!(!w.state.groups.contains_key(&f.inner));
    check_invariants(&w.state);
}

#[test]
fn a_folder_moved_back_out_in_another_window_takes_its_new_tab_out_of_the_outer_folder() {
    let mut w = World::new();
    let f = folders_in_two_windows(&mut w);
    move_folder(&mut w, &f.inner_copy, Some(&f.outer_copy));
    move_folder(&mut w, &f.inner_copy, None);
    check_invariants(&w.state);
    assert_eq!(w.state.groups[&f.inner].parent_id, None);
    assert!(!w.state.groups[&f.outer].tab_ids.contains(&f.blank));
    assert!(w.state.groups[&f.inner].tab_ids.contains(&f.blank));
    w.act(Action::CloseGroup { group: f.outer });
    assert!(
        w.state.tab(f.blank.as_str()).is_some(),
        "the New Tab stays with its own folder"
    );
    assert!(w.state.groups.contains_key(&f.inner));
    check_invariants(&w.state);
}

#[test]
fn a_folder_moved_back_out_in_another_window_takes_out_a_new_tab_held_by_its_blank_only_child() {
    let mut w = World::new();
    let f = folders_in_two_windows(&mut w);
    w.act(Action::GroupTabs {
        tabs: vec![f.blank.clone()],
        name: "Blank only".into(),
        pinned: false,
    });
    let child = w
        .state
        .groups
        .values()
        .find(|g| g.name == "Blank only")
        .map(|g| g.id.clone())
        .expect("the blank-only folder");
    assert_eq!(w.state.groups[&child].parent_id.as_ref(), Some(&f.inner));
    move_folder(&mut w, &f.inner_copy, Some(&f.outer_copy));
    check_invariants(&w.state);
    assert!(w.state.groups[&f.outer].tab_ids.contains(&f.blank));
    move_folder(&mut w, &f.inner_copy, None);
    check_invariants(&w.state);
    assert_eq!(w.state.groups[&f.inner].parent_id, None);
    assert!(!w.state.groups[&f.outer].tab_ids.contains(&f.blank));
    assert!(w.state.groups[&f.inner].tab_ids.contains(&f.blank));
    assert!(w.state.groups[&child].tab_ids.contains(&f.blank));
    w.act(Action::CloseGroup { group: f.outer });
    assert!(
        w.state.tab(f.blank.as_str()).is_some(),
        "the New Tab stays with its own folder"
    );
    assert!(w.state.groups.contains_key(&child));
    check_invariants(&w.state);
}

#[test]
fn an_outer_folder_ungrouped_in_another_window_lets_go_of_the_nested_folder_s_new_tab() {
    let mut w = World::new();
    let f = folders_in_two_windows(&mut w);
    move_folder(&mut w, &f.inner_copy, Some(&f.outer_copy));
    w.act(Action::Ungroup {
        group: f.outer_copy.clone(),
    });
    check_invariants(&w.state);
    assert!(!w.state.groups.contains_key(&f.outer));
    assert_eq!(w.state.groups[&f.inner].parent_id, None);
    assert!(w.state.groups[&f.inner].tab_ids.contains(&f.blank));
}
