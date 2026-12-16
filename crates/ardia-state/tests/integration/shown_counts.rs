use crate::common::World;
use ardia_state::{Action, GroupPatch};

fn counted(counts: &[(&'static str, u64)], field: &str) -> u64 {
    counts
        .iter()
        .filter(|(name, _)| *name == field)
        .map(|(_, by)| by)
        .sum()
}

fn collapse(group: &ardia_state::GroupId, collapsed: bool) -> Action {
    Action::UpdateGroup {
        group: group.clone(),
        patch: GroupPatch {
            collapsed: Some(collapsed),
            ..GroupPatch::default()
        },
    }
}

#[test]
fn collapsing_a_group_over_its_active_tab_counts_one_kept_tab_and_the_header_hide_once() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "a.com");
    let b = w.open_tab(&win, "b.com");
    w.act(Action::GroupTabs {
        tabs: vec![a.clone(), b.clone()],
        name: "Work".into(),
        pinned: false,
    });
    let group = w
        .state
        .groups
        .values()
        .find(|g| g.name == "Work")
        .map(|g| g.id.clone())
        .expect("the group");
    w.act(Action::ActivateTab { tab: b.clone() });
    let collapsed = w.act(collapse(&group, true)).counts;
    assert_eq!(counted(&collapsed, "group_tabs_kept"), 1, "{collapsed:?}");
    assert_eq!(
        w.state.groups[&group].shown_tab_ids.as_deref(),
        Some(&[b.clone()][..])
    );
    let again = w.act(Action::ActivateTab { tab: b }).counts;
    assert_eq!(counted(&again, "group_tabs_kept"), 0, "{again:?}");
    let other = w.open_tab(&win, "c.com");
    w.act(Action::ActivateTab { tab: a });
    let kept = w.act(Action::ActivateTab { tab: other }).counts;
    assert_eq!(counted(&kept, "group_tabs_kept"), 0, "{kept:?}");
    let hidden = w
        .act(Action::UpdateGroup {
            group: group.clone(),
            patch: GroupPatch {
                shown_tab_ids: Some(Vec::new()),
                ..GroupPatch::default()
            },
        })
        .counts;
    assert_eq!(counted(&hidden, "group_header_hides"), 1, "{hidden:?}");
    let opened = w.act(collapse(&group, false)).counts;
    assert_eq!(counted(&opened, "group_header_hides"), 0, "{opened:?}");
    assert_eq!(counted(&opened, "group_tabs_kept"), 0, "{opened:?}");
}

#[test]
fn a_peek_counts_as_shown_again_only_when_its_source_tab_comes_back() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "a.com");
    let b = w.open_tab(&win, "b.com");
    w.act(Action::ActivateTab { tab: a.clone() });
    let opened = w
        .act(Action::OpenPeek {
            window: win.clone(),
            url: "peek.com".into(),
            source: Some(a.clone()),
        })
        .counts;
    assert_eq!(counted(&opened, "peeks_shown_again"), 0, "{opened:?}");
    let away = w.act(Action::ActivateTab { tab: b }).counts;
    assert!(w.state.shown_peek(win.as_str()).is_none());
    assert_eq!(counted(&away, "peeks_shown_again"), 0, "{away:?}");
    let back = w.act(Action::ActivateTab { tab: a.clone() }).counts;
    assert!(w.state.shown_peek(win.as_str()).is_some());
    assert_eq!(counted(&back, "peeks_shown_again"), 1, "{back:?}");
    let still = w.act(Action::ActivateTab { tab: a }).counts;
    assert_eq!(counted(&still, "peeks_shown_again"), 0, "{still:?}");
}
