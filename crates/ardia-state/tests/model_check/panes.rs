use super::*;
use ardia_state::splits::{PaneDirection, SplitSide};

fn pane_moves(s: &BrowserState, a: &mut Vec<Action>) {
    for w in s.windows.values() {
        let window = w.id.clone();
        let t = &w.tab_ids;
        if t.len() < 2 {
            continue;
        }
        let Some(v) = s.splits.values().find(|v| v.window_id == window) else {
            a.push(split(&t[..2]));
            a.push(Action::SplitLinkTab {
                tab: t[0].clone(),
                page: t[1].clone(),
            });
            if t.len() == 3 {
                a.push(split(t));
                a.push(Action::OpenSplitPane {
                    window,
                    side: SplitSide::Right,
                    url: None,
                });
            }
            continue;
        };
        let split = v.id.clone();
        let panes = v.tab_ids();
        let first = &panes[0];
        let last = panes.last().unwrap();
        a.extend([
            Action::FlipSplit {
                split: split.clone(),
            },
            Action::ReverseSplit {
                split: split.clone(),
            },
            Action::SwapPanes {
                a: first.clone(),
                b: last.clone(),
            },
            Action::MovePane {
                tab: last.clone(),
                direction: PaneDirection::Left,
            },
            Action::MovePane {
                tab: first.clone(),
                direction: PaneDirection::Down,
            },
            Action::RemoveFromSplit { tab: last.clone() },
            Action::Unsplit {
                split: split.clone(),
            },
        ]);
        if stacked(s) {
            a.push(Action::RestackSplit {
                split: split.clone(),
                stack_sizes: [1., 3.],
            });
        }
        if v.slots.len() == 2 {
            for sizes in [
                [3., 1.],
                [f64::MAX, f64::MAX],
                [1e-308, 1e308],
                [0., 1.],
                [f64::NAN, 1.],
                [f64::INFINITY, 1.],
            ] {
                a.push(Action::ResizeSplit {
                    split: split.clone(),
                    sizes: sizes.into(),
                });
            }
        }
        if let Some(tab) = t.iter().find(|id| !panes.contains(id)) {
            a.extend([
                Action::DropIntoSplit {
                    tab: tab.clone(),
                    anchor: first.clone(),
                    side: SplitSide::Bottom,
                },
                Action::PutTabInPane {
                    pane: first.clone(),
                    tab: tab.clone(),
                },
                Action::ReplaceSplitPane {
                    pane: last.clone(),
                    tab: tab.clone(),
                },
            ]);
        }
        for tab in panes {
            if s.tabs[&tab].shows_new_tab() {
                a.push(Action::RemoveEmptySplitPane { tab });
            }
        }
    }
}

#[test]
fn panes() {
    explore(
        "panes",
        seed(3),
        pane_moves,
        &[
            ("stacked", |_, n| stacked(&n.s)),
            ("restacked", |_, n| {
                let s = &n.s;
                s.splits.values().any(|v| {
                    v.slots.iter().any(|x| {
                        matches!(
                            x,
                            SplitSlot::Stack {
                                stack_sizes: [0.25, 0.75],
                                ..
                            }
                        )
                    })
                })
            }),
            ("vertical", |_, n| {
                n.s.splits
                    .values()
                    .any(|v| v.orientation == Orientation::Vertical)
            }),
            ("empty pane", |_, n| {
                n.s.splits
                    .values()
                    .any(|v| v.tab_ids().iter().any(|id| n.s.tabs[id].shows_new_tab()))
            }),
            ("replaced", |_, n| {
                !n.s.closed.tabs.is_empty() && !n.s.splits.is_empty()
            }),
        ],
        Some(6),
        7,
    );
}

fn mirror_moves(s: &BrowserState, a: &mut Vec<Action>) {
    if s.windows.len() > 2 || s.tabs.len() > 7 {
        return;
    }
    for w in s.windows.values() {
        let t = &w.tab_ids;
        if s.newest_closed(Some(&w.id)).is_some() {
            a.push(Action::ReopenClosed {
                window: Some(w.id.clone()),
            });
            continue;
        }
        if t.len() > 1 && !s.splits.values().any(|v| v.window_id == w.id) {
            a.push(split(&t[..2]));
        }
        if t.len() == 3
            && let Some(v) = s
                .splits
                .values()
                .find(|v| v.window_id == w.id && v.pane_count() == 2)
            && let Some(tab) = t.iter().find(|id| !v.contains(id.as_str()))
        {
            a.push(Action::DropIntoSplit {
                tab: tab.clone(),
                anchor: v.tab_ids()[0].clone(),
                side: SplitSide::Bottom,
            });
        }
        for tab in t {
            let p = &s.tabs[tab].pin;
            if p.is_some() {
                a.push(pin(tab, None));
            } else if !s.tabs.values().any(|u| u.pin.is_some()) && w.active_tab() != Some(tab) {
                a.push(pin(tab, Some(TabPin::Row)));
                a.push(pin(tab, Some(TabPin::TILE)));
            }
            if s.split_of(tab.as_str()).is_some() || p.is_some() {
                a.push(Action::TearOffTabs {
                    tabs: vec![tab.clone()],
                    frame: None,
                });
                a.push(close(tab, false));
            }
        }
    }
}

#[test]
fn mirrors() {
    let mut w = seed(2);
    let win = w.act(open(WindowKind::Main)).window.unwrap();
    w.open_tab(&win, "https://d.test/");
    explore(
        "mirrors",
        w,
        mirror_moves,
        &[
            ("mirrored", |_, n| mirrored(&n.s)),
            ("stack with mirrors", |_, n| stacked(&n.s) && mirrored(&n.s)),
            ("both split", |_, n| n.s.splits.len() >= 2),
            ("tear off", |_, n| n.s.windows.len() == 3),
            ("reopened", |_, n| {
                matches!(
                    n.trace.last().map(AsRef::as_ref),
                    Some(Step::Apply(a)) if matches!(a.as_ref(), Action::ReopenClosed { .. })
                ) && n.s.closed.tabs.is_empty()
            }),
            ("closed", |_, n| !n.s.closed.tabs.is_empty()),
            ("pinned split", |_, n| {
                mirrored(&n.s) && !n.s.splits.is_empty()
            }),
        ],
        Some(6),
        3,
    );
}
