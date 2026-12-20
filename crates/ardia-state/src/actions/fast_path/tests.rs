use super::*;
use crate::persistence::session::{LoadOptions, SessionData};
use proptest::prelude::*;

fn fixture(flags: u8) -> BrowserState {
    let mut state = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 0);
    let ids = IdGen::with_launch("fixture");
    let mut now = 0;
    let mut run = |action| {
        now += 1;
        state.apply(action, now, &ids).unwrap()
    };
    let open = || Action::OpenWindow {
        kind: WindowKind::Main,
        profile: None,
        url: None,
        frame: None,
    };
    let window = run(open()).window.unwrap();
    let tabs: Vec<_> = (0..7)
        .map(|i| {
            run(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some(format!("https://site{i}.example/")),
                    ..Default::default()
                },
            })
            .tab
            .unwrap()
        })
        .collect();
    for (tab, pin) in tabs.iter().zip([TabPin::TILE, TabPin::Row]) {
        run(Action::SetPin {
            tab: tab.clone(),
            pin: Some(pin),
        });
    }
    let group = run(Action::GroupTabs {
        tabs: tabs[2..6].to_vec(),
        name: "Folder".into(),
        pinned: true,
    })
    .group
    .unwrap();
    run(Action::SplitTabs {
        tabs: tabs[4..6].to_vec(),
        orientation: Orientation::Horizontal,
    });
    if flags & 1 != 0 {
        run(Action::UpdateGroup {
            group,
            patch: GroupPatch {
                collapsed: Some(true),
                ..Default::default()
            },
        });
    }
    if flags & 2 != 0 {
        run(Action::UpdateSettings {
            patch: SettingsPatch::new().set("shareTabsAcrossWindows", true),
            from_sync: false,
        });
    }
    if flags & 4 != 0 {
        let second = run(open()).window.unwrap();
        let copy = state.windows[&second]
            .tab_ids
            .iter()
            .find(|id| state.tabs[*id].pin.is_some())
            .unwrap()
            .clone();
        state
            .apply(Action::ActivateTab { tab: copy }, 100, &ids)
            .unwrap();
        assert_ne!(state.frozen_count, 0);
    }
    if flags & 8 != 0 {
        state
            .apply(
                Action::OpenPeek {
                    window,
                    url: "https://peek.example/".into(),
                    source: None,
                },
                110,
                &ids,
            )
            .unwrap();
    }
    state
}

fn full_settled_reduce(
    state: &BrowserState,
    action: Action,
    now: Millis,
) -> (BrowserState, Outcome) {
    let mut next = state.clone();
    let ids = IdGen::with_launch("step");
    let mut tx = Tx::new(&mut next, now, &ids);
    tx.run(action).unwrap();
    let out = std::mem::take(&mut tx.out);
    next.settled_with(state, now, &ids, Some(out), &HashSet::new(), None)
}

#[test]
fn eligible_tabs_skip_structural_settlement() {
    let state = fixture(0);
    assert!(!state.splits.is_empty());
    for tab in state.tabs.keys() {
        assert!(state.is_fast_activate(&Action::ActivateTab { tab: tab.clone() }));
        assert!(state.is_fast_live_update(&Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                title: Some("Page".into()),
                ..Default::default()
            },
        }));
    }
    let shared = fixture(15);
    for (id, tab) in shared.tabs.iter() {
        assert!(!shared.is_fast_activate(&Action::ActivateTab { tab: id.clone() }));
        assert_eq!(
            shared.is_fast_live_update(&Action::UpdatePage {
                tab: id.clone(),
                update: PageUpdate {
                    progress: Some(0.4),
                    security: Some(SecurityState::Secure),
                    ..Default::default()
                },
            }),
            !tab.live.peek
        );
    }
}

fn step(state: &BrowserState, index: u16, kind: u8) -> Action {
    let tab = state
        .tabs
        .get_index(usize::from(index) % state.tabs.len())
        .unwrap()
        .0
        .clone();
    let mut update = PageUpdate {
        progress: Some(f32::from(index) / 65535.0),
        ..Default::default()
    };
    match kind {
        0..=2 => return Action::ActivateTab { tab },
        3 => update.title = Some(format!("Page {index}")),
        4 => update.favicon = Some(Some(format!("https://site.example/{index}"))),
        5 => update.security = Some(SecurityState::Secure),
        6 => update.url = Some(format!("https://site.example/{index}")),
        7 => update.engine_tab_id = Some(Some(index.to_string())),
        8 => update.requested = Some("https://site.example/".into()),
        9 => {}
        _ => {
            update.audible = Some(index.is_multiple_of(2));
            update.loading = Some(true);
            update.can_go_back = Some(true);
            update.can_go_forward = Some(false);
        }
    }
    Action::UpdatePage { tab, update }
}

fn assert_equivalent(state: &BrowserState, full: &BrowserState, prior_seq: u64) {
    assert_eq!(state.frozen_count, full.actual_frozen_count());
    assert_eq!(state.tabs.len(), full.tabs.len());
    for (id, tab) in state.tabs.iter() {
        let expected = &full.tabs[id];
        if expected.page.nav_seq > prior_seq {
            assert!(tab.page.nav_seq > prior_seq);
            let mut actual = (**tab).clone();
            actual.page.nav_seq = expected.page.nav_seq;
            assert_eq!(actual, **expected);
        } else {
            assert_eq!(tab, expected);
        }
    }
    assert_eq!(state.windows, full.windows);
    assert_eq!(state.groups, full.groups);
    assert_eq!(state.splits, full.splits);
    assert_eq!(state.deselected, full.deselected);
    assert_eq!(state.focus_order, full.focus_order);
    assert_eq!(state.cleared, full.cleared);
    assert_eq!(state.session_json(), full.session_json());
}

#[test]
fn a_history_update_does_not_change_a_frozen_pins_opening_link() {
    let state = fixture(4);
    let (copy, holder) = state
        .tabs
        .values()
        .find_map(|t| match &t.page.kind {
            PageKind::Frozen { holder } => Some((t.id.clone(), holder.clone())),
            _ => None,
        })
        .unwrap();
    for tab in [holder, copy] {
        let action = Action::UpdatePage {
            tab,
            update: PageUpdate {
                can_go_back: Some(true),
                ..Default::default()
            },
        };
        assert!(state.is_fast_live_update(&action));
        let (full, expected) = full_settled_reduce(&state, action.clone(), 200);
        let (fast, outcome) = state
            .reduce(action, 200, &IdGen::with_launch("step"))
            .unwrap();
        assert_eq!(outcome, expected);
        assert_eq!(fast.tabs, full.tabs);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn apply_matches_full_settlement(
        flags in 0u8..16,
        steps in prop::collection::vec((any::<u16>(), 0u8..11), 24),
    ) {
        let mut state = fixture(flags);
        for (i, (index, kind)) in steps.into_iter().enumerate() {
            let action = step(&state, index, kind);
            let now = 200 + i as i64;
            let prior_seq = state.tabs.values().map(|tab| tab.page.nav_seq).max().unwrap();
            let (full, outcome) = full_settled_reduce(&state, action.clone(), now);
            let (reduced, out) = state.reduce(action.clone(), now, &IdGen::with_launch("step")).unwrap();
            prop_assert_eq!(&out, &outcome);
            assert_equivalent(&reduced, &full, prior_seq);
            let applied = state.apply(action, now, &IdGen::with_launch("step")).unwrap();
            prop_assert_eq!(applied, outcome);
            assert_equivalent(&state, &full, prior_seq);
        }
    }
}
