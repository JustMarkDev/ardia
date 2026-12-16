use crate::common::{World, check_invariants};
use ardia_state::actions::{Action, GroupPatch, NewTab};
use ardia_state::model::{Orientation, TabLayout};
use ardia_state::settings::{AfterClosingTab, NewTabPosition, SettingsPatch, TabStripMode};
use ardia_state::strip_mode::{new_tab_position_in, returns_to_source, strip_mode_of};
use ardia_state::{TabId, WindowId};

fn set(w: &mut World, patch: SettingsPatch) {
    w.act(Action::UpdateSettings {
        patch,
        from_sync: false,
    });
}

fn strip(mode: TabStripMode, hosts: &[&str]) -> (World, WindowId, Vec<TabId>) {
    let mut w = World::new();
    set(
        &mut w,
        SettingsPatch::new()
            .set("tabLayout", TabLayout::Top)
            .set("tabStripMode", mode)
            .set("cmdClickCreatesTabGroup", false),
    );
    let win = w.open();
    let first = w.active(&win);
    w.act(Action::Navigate {
        tab: first.clone(),
        input: format!("{}.com", hosts[0]),
    });
    let mut ids = vec![first];
    for h in &hosts[1..] {
        let tab = w
            .act(Action::NewTab {
                window: win.clone(),
                tab: NewTab {
                    url: Some(format!("{h}.com")),
                    background: true,
                    ..NewTab::default()
                },
            })
            .tab
            .expect("a tab");
        ids.push(tab);
    }
    w.act(Action::ActivateTab {
        tab: ids[0].clone(),
    });
    (w, win, ids)
}

fn names(w: &World, win: &WindowId) -> Vec<String> {
    w.order(win)
        .iter()
        .map(|t| {
            let url = &w.state.tabs[t].url;
            let host = url
                .trim_start_matches("https://")
                .trim_end_matches('/')
                .trim_end_matches(".com");
            if host.is_empty() {
                format!("new:{t}")
            } else {
                host.to_owned()
            }
        })
        .collect()
}

#[test]
fn the_mode_applies_only_to_windows_with_tabs_across_the_top() {
    let (mut w, win, _) = strip(TabStripMode::Genius, &["a"]);
    assert_eq!(strip_mode_of(&w.state, win.as_str()), TabStripMode::Genius);
    set(
        &mut w,
        SettingsPatch::new().set("tabLayout", TabLayout::Sidebar),
    );
    assert_eq!(strip_mode_of(&w.state, win.as_str()), TabStripMode::Classic);
}

#[test]
fn genius_opens_a_link_after_its_source_and_the_tabs_already_opened_from_it() {
    let (mut w, win, ids) = strip(TabStripMode::Genius, &["a", "b", "c"]);
    w.open_child(&win, &ids[0], "x.com", true);
    w.open_child(&win, &ids[0], "y.com", true);
    w.open_child(&win, &ids[0], "z.com", false);
    assert_eq!(names(&w, &win), ["a", "x", "y", "z", "b", "c"]);
    check_invariants(&w.state);
}

#[test]
fn genius_lands_a_later_foreground_link_after_the_earlier_ones() {
    let (mut w, win, ids) = strip(TabStripMode::Genius, &["a", "b"]);
    w.open_child(&win, &ids[0], "x.com", true);
    w.open_child(&win, &ids[0], "y.com", true);
    w.open_child(&win, &ids[0], "z.com", false);
    w.act(Action::ActivateTab {
        tab: ids[0].clone(),
    });
    w.open_child(&win, &ids[0], "q.com", false);
    assert_eq!(names(&w, &win), ["a", "x", "y", "z", "q", "b"]);
}

#[test]
fn genius_lands_a_background_link_after_an_earlier_foreground_one() {
    let (mut w, win, ids) = strip(TabStripMode::Genius, &["a", "b"]);
    w.open_child(&win, &ids[0], "y.com", true);
    w.open_child(&win, &ids[0], "z.com", false);
    w.act(Action::ActivateTab {
        tab: ids[0].clone(),
    });
    w.open_child(&win, &ids[0], "q.com", true);
    assert_eq!(names(&w, &win), ["a", "y", "z", "q", "b"]);
}

#[test]
fn simple_keeps_the_browsers_own_placement() {
    let (mut w, win, ids) = strip(TabStripMode::Simple, &["a", "b", "c"]);
    w.open_child(&win, &ids[0], "x.com", true);
    w.open_child(&win, &ids[0], "z.com", false);
    assert_eq!(names(&w, &win), ["a", "z", "x", "b", "c"]);
}

#[test]
fn genius_opens_cmd_t_after_the_active_tab_until_the_user_chooses_a_position() {
    let (mut w, win, ids) = strip(TabStripMode::Genius, &["a", "b", "c"]);
    w.act(Action::ActivateTab {
        tab: ids[1].clone(),
    });
    assert_eq!(
        new_tab_position_in(&w.state, win.as_str()),
        NewTabPosition::NextToCurrent
    );
    let n = w.open_tab(&win, "");
    assert_eq!(w.order(&win)[2], n);
    set(
        &mut w,
        SettingsPatch::new().set("newTabPosition", NewTabPosition::Bottom),
    );
    assert_eq!(
        new_tab_position_in(&w.state, win.as_str()),
        NewTabPosition::Bottom
    );
    let m = w.open_tab(&win, "");
    assert_eq!(w.order(&win).last(), Some(&m));
}

#[test]
fn genius_returns_to_the_source_when_you_close_a_link_tab_you_never_left() {
    let (mut w, win, ids) = strip(TabStripMode::Genius, &["a", "b", "c", "d"]);
    let b = ids[1].clone();
    w.act(Action::ActivateTab { tab: b.clone() });
    let x = w.open_child(&win, &b, "x.com", false);
    w.act(Action::ActivateTab {
        tab: ids[3].clone(),
    });
    w.act(Action::ActivateTab { tab: x.clone() });
    w.close(&[&x]);
    assert_ne!(w.active(&win), b, "a detour you left isn't one any more");
    w.act(Action::ActivateTab { tab: b.clone() });
    let y = w.open_child(&win, &b, "y.com", false);
    assert_eq!(w.active(&win), y);
    let out = w.close(&[&y]);
    assert_eq!(w.active(&win), b);
    let profile = w.default_profile();
    assert_eq!(
        w.state.windows[&win].chrome.strip_returns.get(&profile),
        Some(&b),
        "the strip learns it went back, to restore its scroll"
    );
    assert!(out.counts.contains(&("tab_strip_returns_to_source", 1)));
    w.act(Action::ActivateTab {
        tab: ids[0].clone(),
    });
    assert!(w.state.windows[&win].chrome.strip_returns.is_empty());
    check_invariants(&w.state);
}

#[test]
fn closing_one_pane_of_a_split_keeps_the_other_pane_even_when_a_link_opened_it() {
    let (mut w, win, ids) = strip(TabStripMode::Genius, &["a", "b", "c", "d"]);
    let b = ids[1].clone();
    let c = ids[2].clone();
    w.act(Action::ActivateTab { tab: b.clone() });
    let x = w.open_child(&win, &b, "x.com", false);
    w.act(Action::SplitTabs {
        tabs: vec![x.clone(), c.clone()],
        orientation: Orientation::Horizontal,
    });
    w.act(Action::ActivateTab { tab: x.clone() });
    assert_eq!(w.active(&win), x);
    w.close(&[&x]);
    assert_eq!(w.active(&win), c);
    check_invariants(&w.state);
}

#[test]
fn return_to_source_gives_way_to_an_explicit_choice_and_ends_when_the_source_is_gone() {
    let (mut w, win, ids) = strip(TabStripMode::Genius, &["a", "b", "c", "d"]);
    let b = ids[1].clone();
    w.act(Action::ActivateTab { tab: b.clone() });
    set(
        &mut w,
        SettingsPatch::new().set("afterClosingTab", AfterClosingTab::TabBelow),
    );
    assert!(!returns_to_source(&w.state, win.as_str()));
    let x = w.open_child(&win, &b, "x.com", false);
    w.close(&[&x]);
    assert_eq!(w.active(&win), ids[2], "the chosen tab below wins");
    set(
        &mut w,
        SettingsPatch::new().set("afterClosingTab", AfterClosingTab::PreviouslyActive),
    );
    assert!(returns_to_source(&w.state, win.as_str()));
    w.act(Action::ActivateTab { tab: b.clone() });
    let y = w.open_child(&win, &b, "y.com", false);
    w.close(&[&b]);
    w.close(&[&y]);
    assert!(w.state.tabs.get(&b).is_none());
    assert!(w.state.windows[&win].chrome.strip_returns.is_empty());
}

#[test]
fn a_background_link_selected_later_is_not_a_detour() {
    let (mut w, win, ids) = strip(TabStripMode::Genius, &["a", "b", "c"]);
    let x = w.open_child(&win, &ids[0], "x.com", true);
    w.act(Action::ActivateTab { tab: x.clone() });
    let out = w.close(&[&x]);
    assert!(!out.counts.contains(&("tab_strip_returns_to_source", 1)));
    assert!(w.state.windows[&win].chrome.strip_returns.is_empty());
}

#[test]
fn a_foreground_link_opened_before_genius_is_not_a_detour() {
    let (mut w, win, ids) = strip(TabStripMode::Simple, &["a", "b"]);
    let x = w.open_child(&win, &ids[0], "x.com", false);
    w.act(Action::ActivateTab {
        tab: ids[0].clone(),
    });
    set(
        &mut w,
        SettingsPatch::new().set("tabStripMode", TabStripMode::Genius),
    );
    w.act(Action::ActivateTab { tab: x.clone() });
    w.close(&[&x]);
    assert!(w.state.windows[&win].chrome.strip_returns.is_empty());
}

#[test]
fn a_source_inside_a_collapsed_group_still_takes_the_close() {
    let (mut w, win, ids) = strip(TabStripMode::Genius, &["a", "b", "c"]);
    let b = ids[1].clone();
    w.act(Action::GroupTabs {
        tabs: vec![b.clone(), ids[2].clone()],
        name: "Trip".into(),
        pinned: false,
    });
    let group = w.state.group_of(b.as_str()).map(|g| g.id.clone()).unwrap();
    w.act(Action::ActivateTab { tab: b.clone() });
    let y = w.open_child(&win, &b, "y.com", false);
    w.act(Action::UpdateGroup {
        group,
        patch: GroupPatch {
            collapsed: Some(true),
            ..GroupPatch::default()
        },
    });
    w.close(&[&y]);
    assert_eq!(w.active(&win), b);
}

#[test]
fn classic_closes_a_link_tab_by_after_closing_tab_as_before() {
    let (mut w, win, ids) = strip(TabStripMode::Classic, &["a", "b", "c"]);
    let b = ids[1].clone();
    w.act(Action::ActivateTab { tab: b.clone() });
    let y = w.open_child(&win, &b, "y.com", false);
    let out = w.close(&[&y]);
    assert!(w.state.windows[&win].chrome.strip_detours.is_empty());
    assert!(!out.counts.contains(&("tab_strip_returns_to_source", 1)));
}
