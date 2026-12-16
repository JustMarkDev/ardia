use crate::common::{World, check_invariants};
use ardia_state::actions::Action;
use ardia_state::ids::{TabId, WindowId};
use ardia_state::settings::{AfterClosingTab, SettingsPatch};

fn world(after: AfterClosingTab) -> (World, WindowId, TabId) {
    let mut w = World::new();
    w.act(Action::UpdateSettings {
        patch: SettingsPatch::new().set("afterClosingTab", after),
        from_sync: false,
    });
    let win = w.open();
    let blank = w.order(&win)[0].clone();
    (w, win, blank)
}

fn group(w: &mut World, tabs: &[&TabId], name: &str) -> ardia_state::GroupId {
    w.act(Action::GroupTabs {
        tabs: tabs.iter().map(|t| (*t).clone()).collect(),
        name: name.into(),
        pinned: false,
    })
    .group
    .expect("a group")
}

fn close(w: &mut World, tab: &TabId) {
    w.act(Action::ActivateTab { tab: tab.clone() });
    w.act(Action::CloseTabs {
        tabs: vec![tab.clone()],
        last_closes_window: false,
    });
    check_invariants(&w.state);
}

#[test]
fn tab_below_at_the_bottom_of_a_group_stays_in_the_group() {
    let (mut w, win, _blank) = world(AfterClosingTab::TabBelow);
    let a = w.open_tab(&win, "https://a.example/");
    let b = w.open_tab(&win, "https://b.example/");
    let c = w.open_tab(&win, "https://c.example/");
    group(&mut w, &[&a, &b], "G");
    close(&mut w, &b);
    assert_eq!(
        w.active(&win),
        a,
        "the group still has A, so C under it isn't picked"
    );
    let _ = c;
}

#[test]
fn tab_above_at_the_top_of_a_group_stays_in_the_group() {
    let (mut w, win, _blank) = world(AfterClosingTab::TabAbove);
    let a = w.open_tab(&win, "https://a.example/");
    let b = w.open_tab(&win, "https://b.example/");
    group(&mut w, &[&a, &b], "G");
    close(&mut w, &a);
    assert_eq!(w.active(&win), b);
}

#[test]
fn a_nested_group_with_nothing_left_falls_back_to_its_parent_group() {
    let (mut w, win, _blank) = world(AfterClosingTab::TabBelow);
    let a = w.open_tab(&win, "https://a.example/");
    let b = w.open_tab(&win, "https://b.example/");
    let c = w.open_tab(&win, "https://c.example/");
    group(&mut w, &[&a, &b], "Outer");
    group(&mut w, &[&b], "Inner");
    close(&mut w, &b);
    assert_eq!(
        w.active(&win),
        a,
        "Inner is empty, so the pick stays in Outer"
    );
    let _ = c;
}

#[test]
fn a_group_with_no_other_tab_keeps_the_old_rule() {
    let (mut w, win, _blank) = world(AfterClosingTab::TabBelow);
    let a = w.open_tab(&win, "https://a.example/");
    let c = w.open_tab(&win, "https://c.example/");
    group(&mut w, &[&a], "Alone");
    close(&mut w, &a);
    assert_eq!(w.active(&win), c);
}

#[test]
fn tab_below_outside_a_group_is_unchanged() {
    let (mut w, win, _blank) = world(AfterClosingTab::TabBelow);
    let a = w.open_tab(&win, "https://a.example/");
    let b = w.open_tab(&win, "https://b.example/");
    let c = w.open_tab(&win, "https://c.example/");
    group(&mut w, &[&b, &c], "G");
    close(&mut w, &a);
    assert_eq!(
        w.active(&win),
        b,
        "the tab below A is B, first in the group"
    );
}

#[test]
fn a_collapsed_group_s_hidden_tabs_are_skipped() {
    let (mut w, win, _blank) = world(AfterClosingTab::TabBelow);
    let a = w.open_tab(&win, "https://a.example/");
    let b = w.open_tab(&win, "https://b.example/");
    let c = w.open_tab(&win, "https://c.example/");
    let gid = group(&mut w, &[&a, &b], "G");
    w.act(Action::ActivateTab { tab: b.clone() });
    w.act(Action::UpdateGroup {
        group: gid,
        patch: ardia_state::GroupPatch {
            collapsed: Some(true),
            ..Default::default()
        },
    });
    w.act(Action::CloseTabs {
        tabs: vec![b.clone()],
        last_closes_window: false,
    });
    check_invariants(&w.state);
    assert_eq!(
        w.active(&win),
        c,
        "A is hidden in the collapsed group, so the pick leaves it"
    );
    let _ = a;
}

#[test]
fn tab_below_at_top_of_collapsed_group_skips_hidden_siblings() {
    let (mut w, win, _blank) = world(AfterClosingTab::TabBelow);
    let a = w.open_tab(&win, "https://a.example/");
    let b = w.open_tab(&win, "https://b.example/");
    let c = w.open_tab(&win, "https://c.example/");
    let d = w.open_tab(&win, "https://d.example/");
    let gid = group(&mut w, &[&a, &b, &c], "G");
    w.act(Action::ActivateTab { tab: a.clone() });
    w.act(Action::UpdateGroup {
        group: gid,
        patch: ardia_state::GroupPatch {
            collapsed: Some(true),
            ..Default::default()
        },
    });
    w.act(Action::CloseTabs {
        tabs: vec![a.clone()],
        last_closes_window: false,
    });
    check_invariants(&w.state);
    assert_eq!(
        w.active(&win),
        d,
        "B and C are hidden in the collapsed group, so Tab below skips to D"
    );
    let _ = (b, c);
}

#[test]
fn tab_above_at_bottom_of_collapsed_group_skips_hidden_siblings() {
    let (mut w, win, _blank) = world(AfterClosingTab::TabAbove);
    let x = w.open_tab(&win, "https://x.example/");
    let a = w.open_tab(&win, "https://a.example/");
    let b = w.open_tab(&win, "https://b.example/");
    let c = w.open_tab(&win, "https://c.example/");
    let gid = group(&mut w, &[&a, &b, &c], "G");
    w.act(Action::ActivateTab { tab: c.clone() });
    w.act(Action::UpdateGroup {
        group: gid,
        patch: ardia_state::GroupPatch {
            collapsed: Some(true),
            ..Default::default()
        },
    });
    w.act(Action::CloseTabs {
        tabs: vec![c.clone()],
        last_closes_window: false,
    });
    check_invariants(&w.state);
    assert_eq!(
        w.active(&win),
        x,
        "A and B are hidden in the collapsed group, so Tab above skips to X"
    );
    let _ = (a, b);
}
