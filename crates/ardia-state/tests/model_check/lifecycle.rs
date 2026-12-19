use super::*;

fn mru_moves(s: &BrowserState, a: &mut Vec<Action>) {
    for w in s.windows.values() {
        let window = w.id.clone();
        let t = &w.tab_ids;
        for index in [Some(0), Some(t.len()), Some(usize::MAX), None] {
            a.push(Action::SelectTabAt {
                window: window.clone(),
                index,
            });
        }
        for delta in [1, -1, i32::MAX, i32::MIN] {
            a.push(Action::CycleTab {
                window: window.clone(),
                delta,
            });
        }
        if let Some(last) = t.last() {
            a.push(Action::ActivateTab { tab: last.clone() });
            if t.len() > 1 {
                a.push(close(last, false));
            }
        }
        if s.newest_closed(Some(&window)).is_some() {
            a.push(Action::ReopenClosed {
                window: Some(window),
            });
        }
    }
}

#[test]
fn mru() {
    explore(
        "mru",
        seed(3),
        mru_moves,
        &[
            ("reopened", |_, n| {
                matches!(
                    n.trace.last().map(AsRef::as_ref),
                    Some(Step::Apply(a)) if matches!(a.as_ref(), Action::ReopenClosed { .. })
                )
            }),
            ("closed", |_, n| !n.s.closed.tabs.is_empty()),
        ],
        Some(6),
        3,
    );
}

fn pin_moves(s: &BrowserState, a: &mut Vec<Action>) {
    if s.tabs.len() > 4 {
        return;
    }
    for w in s.windows.values() {
        let window = w.id.clone();
        let t = &w.tab_ids;
        let Some(first) = t.first() else {
            continue;
        };
        let last = t.last().unwrap_or(first);
        for tab in [first, last] {
            for index in [0, usize::MAX] {
                a.push(Action::MoveTab {
                    tab: tab.clone(),
                    window: window.clone(),
                    index,
                });
            }
        }
        let pinned: Vec<TabId> = t
            .iter()
            .filter(|id| s.tabs[*id].pin.is_some())
            .cloned()
            .collect();
        if pinned.len() < 2 {
            a.push(Action::PinTabs {
                tabs: vec![last.clone()],
                pin: Some(TabPin::Row),
            });
        }
        if let Some(pin) = pinned.first() {
            a.push(Action::PinTabs {
                tabs: vec![pin.clone()],
                pin: None,
            });
            a.push(Action::ReturnToPinnedUrl { tab: pin.clone() });
            a.push(Action::DropPinnedRows {
                tabs: vec![pin.clone()],
                before: None,
            });
        }
        if t.len() > 1 {
            a.push(Action::MoveTabs {
                tabs: vec![last.clone()],
                window,
                before: Some(first.clone()),
            });
        }
        a.push(Action::DuplicateTab {
            tab: last.clone(),
            background: true,
        });
    }
}

#[test]
fn pins() {
    explore(
        "pins",
        seed(2),
        pin_moves,
        &[
            ("two pins", |_, n| {
                n.s.tabs.values().filter(|t| t.pin.is_some()).count() >= 2
            }),
            ("duplicated", |_, n| n.s.tabs.len() >= 3),
        ],
        Some(6),
        3,
    );
}

fn cleanup_moves(s: &BrowserState, a: &mut Vec<Action>) {
    if s.tabs.len() > 4 {
        return;
    }
    for w in s.windows.values() {
        let window = w.id.clone();
        let t = &w.tab_ids;
        if let Some(last) = t.last() {
            a.push(Action::CleanUpTabs {
                tabs: vec![last.clone()],
            });
            if s.tabs[last].pin.is_none() && !s.tabs.values().any(|u| u.pin.is_some()) {
                a.push(pin(last, Some(TabPin::Row)));
            }
        }
        a.push(Action::ClearUnpinned {
            window: window.clone(),
        });
        a.push(Action::UndoClear {
            window: window.clone(),
        });
        if let Some(entry) = s.cleaned_tabs_for(window.as_str()).last() {
            a.push(Action::RestoreClosed {
                id: entry.id.clone(),
                window: Some(window.clone()),
            });
        }
        if let Some(entry) = s.newest_closed(Some(&window)) {
            a.push(Action::RestoreClosed {
                id: entry.id().clone(),
                window: Some(window.clone()),
            });
        }
        if s.windows.len() > 1 {
            a.push(Action::CloseWindow { window });
        }
    }
    if s.windows.len() < 2 {
        a.push(open(WindowKind::Main));
    }
}

#[test]
fn cleanup() {
    explore(
        "cleanup",
        seed(3),
        cleanup_moves,
        &[
            ("cleaned", |_, n| !n.s.closed.cleaned_tabs.is_empty()),
            ("restored", |_, n| {
                matches!(
                    n.trace.last().map(AsRef::as_ref),
                    Some(Step::Apply(a)) if matches!(a.as_ref(), Action::RestoreClosed { .. })
                )
            }),
            ("two windows", |_, n| n.s.windows.len() == 2),
        ],
        Some(6),
        3,
    );
}
