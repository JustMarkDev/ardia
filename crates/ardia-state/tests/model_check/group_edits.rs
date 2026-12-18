use super::*;
use ardia_state::group_unload::{Minus, unload_group};
use ardia_state::groups::{self, MAX_GROUP_DEPTH};

fn deepest(s: &BrowserState) -> usize {
    s.groups
        .keys()
        .map(|id| groups::depth(&s.groups, id.as_str()))
        .max()
        .unwrap_or_default()
}

fn depth_moves(s: &BrowserState, a: &mut Vec<Action>) {
    let Some(g) = s
        .groups
        .values()
        .max_by_key(|g| groups::depth(&s.groups, g.id.as_str()))
    else {
        a.push(Action::CreateGroup {
            tabs: vec![s.windows[&s.window_order[0]].tab_ids[0].clone()],
            name: "root".into(),
        });
        return;
    };
    let depth = deepest(s);
    if depth <= MAX_GROUP_DEPTH {
        a.push(Action::NewNestedGroup {
            parent: g.id.clone(),
        });
    }
    if depth >= MAX_GROUP_DEPTH - 2 {
        let other = s.groups.values().find(|u| u.name == "G");
        if let Some(u) = other {
            a.push(Action::MoveGroup {
                group: u.id.clone(),
                parent: Some(g.id.clone()),
                pinned: false,
                before: None,
            });
        } else {
            let w = &s.windows[&g.window_id];
            if let Some(t) = w
                .tab_ids
                .iter()
                .find(|id| s.group_of(id.as_str()).is_none())
            {
                a.push(group(std::slice::from_ref(t), false));
            }
        }
    }
}

#[test]
fn nesting() {
    explore(
        "nesting",
        seed(2),
        depth_moves,
        &[
            ("max depth", |_, n| deepest(&n.s) == MAX_GROUP_DEPTH),
            ("moved under parent", |_, n| {
                n.s.groups
                    .values()
                    .any(|g| g.name == "G" && g.parent_id.is_some())
            }),
        ],
        Some(MAX_GROUP_DEPTH + 5),
        3,
    );
}

fn groups_moves(s: &BrowserState, a: &mut Vec<Action>) {
    if s.tabs.len() > 6
        || s.groups.len() > 4
        || s.closed.groups.len() + s.closed.deleted_groups.len() > 1
    {
        return;
    }
    let w = &s.windows[&s.window_order[0]];
    if s.groups.is_empty() {
        if w.tab_ids.len() >= 3 {
            a.push(group(&w.tab_ids[..2], true));
            a.push(Action::CreateGroup {
                tabs: w.tab_ids[..2].to_vec(),
                name: "root".into(),
            });
        }
        if !s.closed.groups.is_empty() {
            a.push(Action::ReopenClosed {
                window: Some(w.id.clone()),
            });
        }
        return;
    }
    if s.groups.len() == 1
        && let Some(t) = w.tab_ids.iter().find(|t| s.group_of(t.as_str()).is_none())
    {
        a.push(group(std::slice::from_ref(t), false));
    }
    for g in s.groups.values() {
        let group = g.id.clone();
        if s.groups.len() < 3 {
            a.push(Action::NewNestedGroup {
                parent: group.clone(),
            });
            a.push(Action::DuplicateGroup {
                group: group.clone(),
            });
        }
        for p in s.groups.values().filter(|p| p.id != group) {
            a.push(Action::MoveGroup {
                group: group.clone(),
                parent: Some(p.id.clone()),
                before: None,
                pinned: p.pinned,
            });
        }
        if g.parent_id.is_some() {
            a.push(Action::MoveGroup {
                group: group.clone(),
                parent: None,
                before: None,
                pinned: !g.pinned,
            });
        }
        a.extend(unload_group(s, &group, Minus::HiddenWhenFolded));
        a.push(Action::Ungroup {
            group: group.clone(),
        });
        if g.parent_id.is_none() {
            a.push(Action::CloseGroup {
                group: group.clone(),
            });
            a.push(Action::DeleteGroup { group });
        }
    }
}

#[test]
fn group_edits() {
    let mut w = seed(3);
    for tab in w.order(&w.state.window_order[0]) {
        w.act(Action::MarkPageMade { tab, engine: None });
    }
    explore(
        "group edits",
        w,
        groups_moves,
        &[
            ("pinned child", |_, n| {
                n.s.groups
                    .values()
                    .any(|g| g.pinned && g.parent_id.is_some())
            }),
            ("duplicate", |_, n| {
                n.s.tabs.len() >= 5 && n.s.groups.len() >= 2
            }),
            ("unloaded", |_, n| {
                n.s.groups
                    .values()
                    .any(|g| g.tab_ids.iter().any(|t| n.s.tabs[t].is_unloaded()))
            }),
            ("folded", |_, n| n.s.groups.values().any(|g| g.collapsed)),
            ("deleted", |_, n| !n.s.closed.deleted_groups.is_empty()),
            ("closed group", |_, n| !n.s.closed.groups.is_empty()),
        ],
        Some(5),
        3,
    );
}
