use super::*;
use crate::actions::{Action, NewTab};
use crate::ids::IdGen;
use crate::store::BrowserStore;
use crate::{TabId, WindowId};

const IDS: u8 = 4;
const OWNERS: u8 = 2;
const TETHERS: [Option<u64>; 3] = [None, Some(1), Some(2)];

#[derive(Clone, Copy, Debug)]
enum Op {
    Record(u8, u8, u8, Option<u64>),
    Forget(u8),
    Release(u64),
    RetainOpen(u8),
}

fn alphabet() -> Vec<Op> {
    let mut ops = Vec::new();
    for copy in 0..IDS {
        for source in 0..IDS {
            for owner in 0..OWNERS {
                for tether in TETHERS {
                    ops.push(Op::Record(copy, source, owner, tether));
                }
            }
        }
        ops.push(Op::Forget(copy));
    }
    ops.push(Op::Release(1));
    ops.push(Op::Release(2));
    for mask in 0..(1u8 << IDS) {
        ops.push(Op::RetainOpen(mask));
    }
    ops
}

fn open_in(mask: u8, id: u8) -> bool {
    mask & (1 << id) != 0
}

fn check_shape(ledger: &ForkLedger<u8, u8>) {
    for (i, f) in ledger.forks.iter().enumerate() {
        assert_ne!(
            Some(&f.copy),
            f.source.as_ref(),
            "a clone is never its own source"
        );
        assert!(
            ledger.forks[i + 1..].iter().all(|g| g.copy != f.copy),
            "each clone is recorded once"
        );
    }
}

fn apply(ledger: &mut ForkLedger<u8, u8>, op: Op) {
    let before = ledger.clone();
    match op {
        Op::Record(copy, source, owner, tether) => {
            let recorded = ledger.record(copy, source, owner, tether);
            let fresh = copy != source
                && before
                    .forks
                    .iter()
                    .all(|f| f.copy != copy && f.source != Some(copy));
            assert_eq!(recorded, fresh);
            if recorded {
                assert_eq!(ledger.verdict(&copy, &owner), CloseVerdict::OwnClone);
                assert_eq!(ledger.fork_of(&copy).and_then(|f| f.source), Some(source));
                assert!(!ledger.is_clone(&source) || before.is_clone(&source));
            } else {
                assert_eq!(ledger.forks, before.forks);
            }
        }
        Op::Forget(tab) => {
            ledger.forget(&tab);
            assert!(!ledger.is_clone(&tab));
            assert!(ledger.forks.iter().all(|f| f.source != Some(tab)));
            assert_eq!(
                ledger.len(),
                before.len() - usize::from(before.is_clone(&tab))
            );
        }
        Op::Release(connection) => {
            let released = ledger.tethered_to(connection);
            assert_eq!(
                ledger.forks, before.forks,
                "listing a connection's clones changes nothing"
            );
            ledger.retain_open(|tab| !released.contains(tab));
            let expected: Vec<u8> = before
                .forks
                .iter()
                .filter(|f| f.tether == Some(connection))
                .map(|f| f.copy)
                .collect();
            assert_eq!(released, expected);
            assert!(
                released.iter().all(|t| before.is_clone(t)),
                "only clones are released"
            );
            assert!(ledger.forks.iter().all(|f| f.tether != Some(connection)));
            let kept: Vec<_> = before
                .forks
                .iter()
                .filter(|f| f.tether != Some(connection))
                .map(|f| Fork {
                    source: f.source.filter(|s| !released.contains(s)),
                    ..f.clone()
                })
                .collect();
            assert_eq!(
                ledger.forks, kept,
                "other owners' clones stay, unlinked only from a clone that closed"
            );
        }
        Op::RetainOpen(mask) => {
            ledger.retain_open(|t| open_in(mask, *t));
            for f in &before.forks {
                assert_eq!(ledger.is_clone(&f.copy), open_in(mask, f.copy));
            }
            for f in &ledger.forks {
                assert!(f.source.is_none_or(|s| open_in(mask, s)));
            }
        }
    }
    for id in 0..IDS {
        for owner in 0..OWNERS {
            let verdict = ledger.verdict(&id, &owner);
            match ledger.fork_of(&id) {
                None => assert_eq!(
                    verdict,
                    CloseVerdict::NotAClone,
                    "a user tab is never closable"
                ),
                Some(f) if f.owner == owner => assert_eq!(verdict, CloseVerdict::OwnClone),
                Some(_) => assert_eq!(verdict, CloseVerdict::OtherOwner),
            }
        }
    }
    check_shape(ledger);
}

#[test]
fn every_three_step_ledger_history_keeps_user_tabs_out_of_agent_reach() {
    let ops = alphabet();
    let mut walked = 0usize;
    for &a in &ops {
        let mut one = ForkLedger::default();
        apply(&mut one, a);
        for &b in &ops {
            let mut two = one.clone();
            apply(&mut two, b);
            for &c in &ops {
                let mut three = two.clone();
                apply(&mut three, c);
                walked += 1;
            }
        }
    }
    assert_eq!(walked, ops.len().pow(3));
}

#[test]
fn every_source_shape_gets_the_same_refusal_as_the_control_socket_rule() {
    for &window in WindowKind::ALL {
        for bits in 0..8u8 {
            let source = ForkSource {
                window,
                private: bits & 1 != 0,
                peek: bits & 2 != 0,
                has_page: bits & 4 != 0,
            };
            let private = source.private || window == WindowKind::Incognito;
            let browsing = matches!(window, WindowKind::Main | WindowKind::LittleArdia);
            let expected = if private {
                Some(ForkRefusal::Private)
            } else if source.peek {
                Some(ForkRefusal::Peek)
            } else if !browsing {
                Some(ForkRefusal::NotABrowsingWindow)
            } else if !source.has_page {
                Some(ForkRefusal::NoPage)
            } else {
                None
            };
            assert_eq!(source.refusal(), expected, "{source:?}");
            assert!(!source.refusal().is_some_and(|r| r.reason().is_empty()));
        }
    }
}

fn two_windows(per_window: usize) -> (BrowserStore, Vec<WindowId>, Vec<Vec<TabId>>) {
    let store = BrowserStore::in_memory(BrowserState::default(), IdGen::with_launch("f"));
    let mut windows = Vec::new();
    let mut tabs = Vec::new();
    for w in 0..2 {
        let window = store
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .expect("a window")
            .window
            .expect("a window id");
        let mut mine = Vec::new();
        for t in 0..per_window {
            mine.push(
                store
                    .dispatch(Action::NewTab {
                        window: window.clone(),
                        tab: NewTab {
                            url: Some(format!("https://w{w}-t{t}.test/")),
                            ..NewTab::default()
                        },
                    })
                    .expect("a tab")
                    .tab
                    .expect("a tab id"),
            );
        }
        windows.push(window);
        tabs.push(mine);
    }
    (store, windows, tabs)
}

#[test]
fn a_background_fork_never_moves_focus_or_touches_its_source_in_any_reachable_layout() {
    for per_window in 1..=3 {
        for focused in 0..2 {
            for active in 0..per_window {
                for source_window in 0..2 {
                    for source in 0..per_window {
                        let (store, windows, tabs) = two_windows(per_window);
                        for (w, mine) in tabs.iter().enumerate() {
                            let pick = if w == focused { active } else { per_window - 1 };
                            store
                                .dispatch(Action::ActivateTab {
                                    tab: mine[pick].clone(),
                                })
                                .expect("activated");
                        }
                        store
                            .dispatch(Action::FocusWindow {
                                window: windows[focused].clone(),
                            })
                            .expect("focused");
                        let before = store.snapshot();
                        let source_id = tabs[source_window][source].clone();
                        assert_eq!(
                            ForkSource::of(&before, source_id.as_str())
                                .and_then(ForkSource::refusal),
                            None
                        );
                        let copy = store
                            .dispatch(Action::DuplicateTab {
                                tab: source_id.clone(),
                                background: true,
                            })
                            .expect("forked")
                            .tab
                            .expect("a clone");
                        let after = store.snapshot();
                        assert_ne!(copy, source_id);
                        assert_eq!(after.focus_order, before.focus_order);
                        for w in &windows {
                            assert_eq!(
                                after.active_tab(w.as_str()).map(|t| t.id.clone()),
                                before.active_tab(w.as_str()).map(|t| t.id.clone()),
                                "the person's active tab stays put"
                            );
                        }
                        let (was, now) = (&before.tabs[&source_id], &after.tabs[&source_id]);
                        assert_eq!(now.url, was.url);
                        assert_eq!(now.page, was.page);
                        assert_eq!(now.window_id, was.window_id);
                        assert_eq!(now.profile_id, was.profile_id);
                        assert_eq!(now.container_id, was.container_id);
                        let clone = &after.tabs[&copy];
                        assert_eq!(clone.window_id, was.window_id);
                        assert_eq!(clone.profile_id, was.profile_id);
                        assert_eq!(clone.container_id, was.container_id);
                        assert_eq!(clone.page.navigation(), Some(was.url.as_str()));
                    }
                }
            }
        }
    }
}

#[test]
fn a_ledger_forgets_clones_the_person_closed_and_unlinks_closed_sources() {
    let (store, windows, tabs) = two_windows(2);
    let source = tabs[0][0].clone();
    let copy = store
        .dispatch(Action::DuplicateTab {
            tab: source.clone(),
            background: true,
        })
        .expect("forked")
        .tab
        .expect("a clone");
    let mut ledger: ForkLedger<TabId, String> = ForkLedger::default();
    assert!(ledger.record(copy.clone(), source.clone(), "agent".into(), Some(7)));
    store
        .dispatch(Action::CloseTabs {
            tabs: vec![source],
            last_closes_window: false,
        })
        .expect("closed");
    let state = store.snapshot();
    ledger.retain_open(|t| state.tab(t.as_str()).is_some());
    assert_eq!(ledger.fork_of(&copy).and_then(|f| f.source.clone()), None);
    assert!(
        ledger.is_clone(&copy),
        "the clone outlives the tab it came from"
    );
    store
        .dispatch(Action::CloseTabs {
            tabs: vec![copy],
            last_closes_window: false,
        })
        .expect("closed");
    let state = store.snapshot();
    ledger.retain_open(|t| state.tab(t.as_str()).is_some());
    assert!(ledger.is_empty());
    assert!(ledger.tethered_to(7).is_empty());
    assert!(state.window(windows[0].as_str()).is_some());
}
