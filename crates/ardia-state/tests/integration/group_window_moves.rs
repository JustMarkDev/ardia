use crate::common::{World, check_invariants};
use ardia_state::actions::Action;
use ardia_state::ids::{GroupId, TabId, WindowId};
use ardia_state::model::{Orientation, TabPin};
use ardia_state::windows::WindowKind;

#[derive(Clone, Copy, Debug)]
enum Split {
    None,
    Inside,
    Across,
    AcrossPinnedRow,
}

#[derive(Clone, Copy, Debug)]
enum Route {
    GroupMenu,
    GroupMenuNewWindow,
    TearOff { with_outside: bool },
    TabsMenu { with_outside: bool },
    Drag { with_outside: bool, landing: usize },
    MergeAllWindows,
}

#[derive(Clone, Copy, Debug)]
struct Case {
    before: usize,
    after: usize,
    members: usize,
    nested: bool,
    split: Split,
    active_in_group: bool,
    target_grouped: bool,
    route: Route,
}

fn routes() -> Vec<Route> {
    let mut all = vec![
        Route::GroupMenu,
        Route::GroupMenuNewWindow,
        Route::MergeAllWindows,
    ];
    for with_outside in [false, true] {
        all.push(Route::TearOff { with_outside });
        all.push(Route::TabsMenu { with_outside });
        for landing in 0..=2 {
            all.push(Route::Drag {
                with_outside,
                landing,
            });
        }
    }
    all
}

fn cases() -> Vec<Case> {
    let mut all = Vec::new();
    for before in 0..=1 {
        for after in 0..=1 {
            for members in 1..=3 {
                for nested in [false, true] {
                    for split in [
                        Split::None,
                        Split::Inside,
                        Split::Across,
                        Split::AcrossPinnedRow,
                    ] {
                        for active_in_group in [false, true] {
                            for target_grouped in [false, true] {
                                for route in routes() {
                                    all.push(Case {
                                        before,
                                        after,
                                        members,
                                        nested,
                                        split,
                                        active_in_group,
                                        target_grouped,
                                        route,
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    all
}

struct Built {
    source: WindowId,
    target: WindowId,
    group: GroupId,
    child: Option<GroupId>,
    members: Vec<TabId>,
    child_members: Vec<TabId>,
    outside: Option<TabId>,
    theirs: Option<(GroupId, Vec<TabId>)>,
}

fn build(w: &mut World, case: Case) -> Option<Built> {
    let source = w.open();
    let seed: Vec<TabId> = w.state.windows[&source].tab_ids.clone();
    let outside_before: Vec<TabId> = (0..case.before)
        .map(|i| w.open_tab(&source, &format!("before{i}.com")))
        .collect();
    let members: Vec<TabId> = (0..case.members)
        .map(|i| w.open_tab(&source, &format!("member{i}.com")))
        .collect();
    let outside_after: Vec<TabId> = (0..case.after)
        .map(|i| w.open_tab(&source, &format!("after{i}.com")))
        .collect();
    if !seed.is_empty() {
        w.close(&seed.iter().collect::<Vec<_>>());
    }
    let group = w
        .act(Action::CreateGroup {
            tabs: members.clone(),
            name: "Moving".into(),
        })
        .group?;
    let child = (case.nested && members.len() >= 2)
        .then(|| {
            w.act(Action::CreateGroup {
                tabs: members[..2].to_vec(),
                name: "Inner".into(),
            })
            .group
        })
        .flatten();
    let outside = outside_after.first().or(outside_before.last()).cloned();
    match case.split {
        Split::None => {}
        Split::Inside if members.len() >= 2 => {
            w.try_act(Action::SplitTabs {
                tabs: vec![members[0].clone(), members[1].clone()],
                orientation: Orientation::Horizontal,
            })
            .ok()?;
        }
        Split::Across => {
            w.try_act(Action::SplitTabs {
                tabs: vec![members[0].clone(), outside.clone()?],
                orientation: Orientation::Horizontal,
            })
            .ok()?;
        }
        Split::AcrossPinnedRow => {
            let row = outside.clone()?;
            w.set_pin(&row, Some(TabPin::Row));
            w.try_act(Action::SplitTabs {
                tabs: vec![members[0].clone(), row],
                orientation: Orientation::Horizontal,
            })
            .ok()?;
        }
        Split::Inside => return None,
    }
    let focus = if case.active_in_group {
        members.last()
    } else {
        outside.as_ref()
    };
    if let Some(focus) = focus {
        w.act(Action::ActivateTab { tab: focus.clone() });
    }
    let target = w.open();
    let a = w.open_tab(&target, "there-a.com");
    let b = w.open_tab(&target, "there-b.com");
    let theirs = if case.target_grouped {
        let id = w
            .act(Action::CreateGroup {
                tabs: vec![a.clone(), b],
                name: "Theirs".into(),
            })
            .group?;
        Some((id.clone(), w.state.groups[&id].tab_ids.clone()))
    } else {
        None
    };
    w.act(Action::ActivateTab { tab: a });
    check_invariants(&w.state);
    let members = w.state.groups.get(&group)?.tab_ids.clone();
    let child_members = child
        .as_ref()
        .and_then(|c| w.state.groups.get(c))
        .map(|c| c.tab_ids.clone())
        .unwrap_or_default();
    Some(Built {
        source,
        target,
        group,
        child,
        members,
        child_members,
        outside,
        theirs,
    })
}

fn carried(built: &Built, with_outside: bool) -> Option<Vec<TabId>> {
    let mut tabs = built.members.clone();
    if with_outside {
        tabs.push(built.outside.clone()?);
    }
    Some(tabs)
}

fn move_by(w: &mut World, built: &Built, route: Route) -> Option<WindowId> {
    match route {
        Route::GroupMenu => {
            w.act(Action::MoveGroupToWindow {
                group: built.group.clone(),
                window: built.target.clone(),
            });
            Some(built.target.clone())
        }
        Route::GroupMenuNewWindow => {
            let profile = w.state.groups[&built.group].profile_id.clone();
            let fresh = w
                .act(Action::OpenWindow {
                    kind: WindowKind::Main,
                    profile: Some(profile),
                    url: None,
                    frame: None,
                })
                .window?;
            let blank: Vec<TabId> = w
                .state
                .view_tabs(fresh.as_str(), None)
                .into_iter()
                .filter(|t| t.url.is_empty() && !t.is_pinned() && !built.members.contains(&t.id))
                .map(|t| t.id.clone())
                .collect();
            w.act(Action::MoveGroupToWindow {
                group: built.group.clone(),
                window: fresh.clone(),
            });
            if !blank.is_empty() {
                w.act(Action::CloseTabs {
                    tabs: blank,
                    last_closes_window: false,
                });
            }
            Some(fresh)
        }
        Route::TearOff { with_outside } => {
            let tabs = carried(built, with_outside)?;
            if w.state.windows[&built.source]
                .tab_ids
                .iter()
                .all(|t| tabs.contains(t))
            {
                return None;
            }
            w.act(Action::TearOffTabs { tabs, frame: None }).window
        }
        Route::TabsMenu { with_outside } => {
            w.act(Action::MoveTabs {
                tabs: carried(built, with_outside)?,
                window: built.target.clone(),
                before: None,
            });
            Some(built.target.clone())
        }
        Route::Drag {
            with_outside,
            landing,
        } => {
            let tabs = carried(built, with_outside)?;
            let last = tabs.last()?.clone();
            let before = w.state.windows[&built.target].tab_ids.get(landing).cloned();
            w.act(Action::MoveTabs {
                tabs,
                window: built.target.clone(),
                before,
            });
            w.act(Action::ActivateTab { tab: last });
            Some(built.target.clone())
        }
        Route::MergeAllWindows => {
            let tabs = w.state.windows[&built.source].tab_ids.clone();
            w.act(Action::MoveTabs {
                tabs,
                window: built.target.clone(),
                before: None,
            });
            Some(built.target.clone())
        }
    }
}

fn assert_block(w: &World, window: &WindowId, block: &[TabId], shown: &str, what: &str) {
    let order = &w.state.windows[window].tab_ids;
    let at: Vec<usize> = block
        .iter()
        .map(|t| {
            order
                .iter()
                .position(|o| o == t)
                .unwrap_or_else(|| panic!("{shown}: {what} member {t} isn't listed"))
        })
        .collect();
    assert!(
        at.windows(2).all(|p| p[1] == p[0] + 1),
        "{shown}: {what} is not one block in order: {at:?}"
    );
}

#[test]
fn moving_a_whole_group_to_any_window_by_any_route_keeps_it_and_its_nested_groups() {
    let mut walked = 0;
    for case in cases() {
        let mut w = World::new();
        let Some(built) = build(&mut w, case) else {
            continue;
        };
        let tabs_before: Vec<TabId> = w.state.tabs.keys().cloned().collect();
        let Some(target) = move_by(&mut w, &built, case.route) else {
            continue;
        };
        walked += 1;
        let shown = format!("{case:?}");
        let group = w
            .state
            .groups
            .get(&built.group)
            .unwrap_or_else(|| panic!("{shown}: the moved group disappeared"));
        assert_eq!(group.window_id, target, "{shown}: group stayed behind");
        let unpinned: Vec<TabId> = built
            .members
            .iter()
            .filter(|t| w.state.tabs.get(*t).is_some_and(|t| t.pin.is_none()))
            .cloned()
            .collect();
        assert_eq!(
            group.tab_ids, unpinned,
            "{shown}: the moved group lost or reordered tabs"
        );
        assert!(
            group.parent_id.is_none(),
            "{shown}: moved root kept a parent"
        );
        for t in &unpinned {
            let tab = w
                .state
                .tabs
                .get(t)
                .unwrap_or_else(|| panic!("{shown}: member {t} was closed"));
            assert_eq!(tab.window_id, target, "{shown}: member {t} stayed behind");
        }
        assert_block(&w, &target, &unpinned, &shown, "the moved group");
        if let Some(child) = &built.child {
            let c = w
                .state
                .groups
                .get(child)
                .unwrap_or_else(|| panic!("{shown}: the nested group disappeared"));
            assert_eq!(c.window_id, target, "{shown}: nested group stayed behind");
            assert_eq!(c.parent_id.as_ref(), Some(&built.group));
            let kept: Vec<TabId> = built
                .child_members
                .iter()
                .filter(|t| unpinned.contains(t))
                .cloned()
                .collect();
            assert_eq!(c.tab_ids, kept);
            assert_block(&w, &target, &kept, &shown, "the nested group");
        }
        if let Some((theirs, members)) = &built.theirs
            && target == built.target
        {
            let g = w
                .state
                .groups
                .get(theirs)
                .unwrap_or_else(|| panic!("{shown}: the target's own group disappeared"));
            assert_eq!(&g.tab_ids, members, "{shown}: the target's group changed");
            assert_block(&w, &target, members, &shown, "the target's group");
        }
        for t in &tabs_before {
            assert!(
                w.state.tabs.contains_key(t),
                "{shown}: tab {t} was dropped by the move"
            );
        }
        check_invariants(&w.state);
    }
    assert!(walked >= 3000, "walked only {walked} cases");
}

#[test]
fn moving_part_of_a_group_leaves_the_rest_grouped_at_home() {
    let mut w = World::new();
    let source = w.open();
    let a = w.open_tab(&source, "a.com");
    let b = w.open_tab(&source, "b.com");
    let c = w.open_tab(&source, "c.com");
    let group = w
        .act(Action::CreateGroup {
            tabs: vec![a.clone(), b.clone(), c.clone()],
            name: "Home".into(),
        })
        .group
        .expect("a group");
    let target = w.open();
    w.act(Action::MoveTabs {
        tabs: vec![a.clone()],
        window: target.clone(),
        before: None,
    });
    let home = &w.state.groups[&group];
    assert_eq!(home.window_id, source);
    assert_eq!(home.tab_ids, vec![b, c]);
    assert_eq!(w.state.tabs[&a].window_id, target);
    assert!(w.state.groups.values().all(|g| !g.tab_ids.contains(&a)));
    check_invariants(&w.state);
}

#[test]
fn tabs_from_two_windows_never_move_together() {
    let mut w = World::new();
    let one = w.open();
    let a = w.open_tab(&one, "a.com");
    let two = w.open();
    let b = w.open_tab(&two, "b.com");
    let three = w.open();
    assert!(
        w.try_act(Action::MoveTabs {
            tabs: vec![a, b],
            window: three,
            before: None,
        })
        .is_err()
    );
}
