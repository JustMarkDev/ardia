use ardia_state::groups::TabGroup;
use ardia_state::persistence::session::SessionData;
use ardia_state::tabs::Tab;
use ardia_state::windows::{BrowserWindow, WindowKind};
use ardia_state::{Action, BrowserState, GroupId, IdGen, ProfileId, TabId, WindowId};
use std::hint::black_box;
use std::time::Instant;

const NOW: i64 = 1_795_624_452_665;

fn add_window(data: &mut SessionData, name: &str, count: usize) -> WindowId {
    let window = WindowId::new(name);
    let profile = ProfileId::default_profile();
    let mut w = BrowserWindow::new(window.clone(), WindowKind::Main, profile.clone(), NOW);
    for i in 0..count {
        let id = TabId::new(format!("{name}-{i}"));
        let tab = Tab::new(
            id.clone(),
            window.clone(),
            profile.clone(),
            "https://example.org/",
            NOW,
        );
        data.tabs.insert(id.clone(), tab);
        w.tab_ids.push(id);
    }
    data.windows.insert(window.clone(), w);
    window
}

#[test]
fn moves_keep_first_occurrences_and_append_when_the_anchor_moves() {
    let ids = IdGen::with_launch("move");
    for count in [6, 40] {
        let mut data = SessionData::default();
        let window = add_window(&mut data, "w", count);
        let state = BrowserState::from_session(data, NOW);
        let order = &state.windows[&window].tab_ids;
        let moving: Vec<_> = order.iter().rev().step_by(2).cloned().collect();
        let remaining: Vec<_> = order.iter().step_by(2).cloned().collect();
        for (anchor, at) in [(&remaining[1], 1), (&moving[0], remaining.len())] {
            let mut tabs = moving.clone();
            tabs.push(moving[0].clone());
            let action = Action::MoveTabs {
                tabs,
                window: window.clone(),
                before: Some(anchor.clone()),
            };
            let (next, _) = state.reduce(action, NOW, &ids).unwrap();
            let mut expected = remaining.clone();
            expected.splice(at..at, moving.iter().cloned());
            assert_eq!(next.windows[&window].tab_ids, expected);
        }
    }
}

#[test]
fn hydration_repairs_membership_and_order_and_counts_each_loss() {
    let mut data = SessionData::default();
    let first = add_window(&mut data, "a", 5);
    let second = add_window(&mut data, "b", 1);
    let profile = ProfileId::default_profile();
    data.window_order = vec![second.clone(), second.clone(), WindowId::new("unknown")];
    data.profile_order = vec![profile.clone(), profile.clone()];
    let w = &mut data.windows[&first];
    let tabs = w.tab_ids.clone();
    w.tab_ids.pop();
    w.tab_ids
        .extend([tabs[1].clone(), TabId::new("b-0"), TabId::new("gone")]);
    w.active_tab_ids.insert(profile.clone(), tabs[4].clone());
    for (name, members) in [("one", &tabs[..3]), ("two", &tabs[2..4])] {
        let group = GroupId::new(name);
        data.groups.insert(
            group.clone(),
            TabGroup::new(group, first.clone(), profile.clone(), members.to_vec(), NOW),
        );
    }
    let (state, discarded) = BrowserState::hydrate(data, NOW);
    assert_eq!(discarded, 8);
    assert_eq!(*state.window_order, [second, first.clone()]);
    assert_eq!(*state.profile_order, [profile]);
    assert_eq!(state.windows[&first].tab_ids, tabs[..4]);
    assert_eq!(state.windows[&first].active_tab(), Some(&tabs[0]));
    assert!(!state.tabs.contains_key(&tabs[4]));
    assert_eq!(state.groups["one"].tab_ids, tabs[..2]);
    assert_eq!(state.groups["two"].tab_ids, tabs[2..4]);
}

#[test]
fn tab_membership_scale() {
    if std::env::var_os("ARDIA_RUNTIME_BENCH").is_none() {
        return;
    }
    let ids = IdGen::with_launch("bench");
    for count in [8, 512, 4096] {
        let mut data = SessionData::default();
        let window = add_window(&mut data, "w", count);
        let action = Action::MoveTabs {
            tabs: data.windows[&window]
                .tab_ids
                .iter()
                .rev()
                .step_by(2)
                .cloned()
                .collect(),
            window,
            before: None,
        };
        let mut hydrate = Vec::new();
        let mut moves = Vec::new();
        let mut selections = Vec::new();
        for _ in 0..31 {
            let session = data.clone();
            let start = Instant::now();
            let (state, discarded) = black_box(BrowserState::hydrate(session, NOW));
            hydrate.push(start.elapsed());
            assert_eq!(discarded, 0);
            let action = action.clone();
            let start = Instant::now();
            let next = black_box(state.reduce(action, NOW, &ids).unwrap());
            moves.push(start.elapsed());
            assert_eq!(next.0.tabs.len(), count);
            let w = &state.windows[&state.window_order[0]];
            let closed = &w.tab_ids[count / 2];
            let gone = std::collections::HashSet::from([closed.clone()]);
            let start = Instant::now();
            let successor = black_box(state.close_successor(&w.id, &w.profile_id, closed, &gone));
            selections.push(start.elapsed());
            assert!(successor.is_some());
        }
        hydrate.sort_unstable();
        moves.sort_unstable();
        selections.sort_unstable();
        println!(
            "PERF\ttab_membership\ttabs={count}\thydrate_ns={}\tmove_ns={}\tselect_ns={}",
            hydrate[hydrate.len() / 2].as_nanos(),
            moves[moves.len() / 2].as_nanos(),
            selections[selections.len() / 2].as_nanos()
        );
    }
}
