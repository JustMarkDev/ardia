use crate::common::{World, check_invariants};
use ardia_state::actions::{Action, PageUpdate};
use ardia_state::auto_clean_up::{candidates, window_sweep};
use ardia_state::ids::IdGen;
use ardia_state::model::{Orientation, TabPin};
use ardia_state::tab_use::{KeptOpen, TabUse};
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, BrowserStore, TabId, WindowId};

const PAGE: &str = "https://subject.example/";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Hidden,
    HiddenSplit,
    Active,
    PaneBesideActive,
    ActiveInUnfocusedWindow,
    Peek,
}

const PLACES: [Place; 6] = [
    Place::Hidden,
    Place::HiddenSplit,
    Place::Active,
    Place::PaneBesideActive,
    Place::ActiveInUnfocusedWindow,
    Place::Peek,
];

impl Place {
    fn on_screen(self) -> bool {
        !matches!(self, Place::Hidden | Place::HiddenSplit)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pinned {
    No,
    Row,
    Group,
}

#[derive(Clone, Copy, Debug)]
struct Case {
    place: Place,
    pinned: Pinned,
    audible: bool,
    in_use: TabUse,
}

fn uses(bits: u8) -> TabUse {
    let mut out = TabUse::NONE;
    for (n, one) in [
        TabUse::PICTURE_IN_PICTURE,
        TabUse::PLAYING,
        TabUse::CAPTURING,
        TabUse::SHARING,
    ]
    .into_iter()
    .enumerate()
    {
        if bits & (1 << n) != 0 {
            out |= one;
        }
    }
    out
}

impl Case {
    fn all() -> Vec<Case> {
        let mut cases = Vec::new();
        for place in PLACES {
            for pinned in [Pinned::No, Pinned::Row, Pinned::Group] {
                if place == Place::Peek && pinned != Pinned::No {
                    continue;
                }
                for bits in 0..32_u8 {
                    let bit = |n: u8| bits & (1 << n) != 0;
                    cases.push(Case {
                        place,
                        pinned,
                        audible: bit(0),
                        in_use: uses(bits >> 1),
                    });
                }
            }
        }
        cases
    }

    fn used(self) -> bool {
        self.place.on_screen() || self.audible || self.in_use != TabUse::NONE
    }

    fn build(self) -> (World, WindowId, TabId) {
        let mut w = World::new();
        let mut window = w.open();
        let beside = w.open_tab(&window, "https://beside.example/");
        let front = w.open_tab(&window, "https://front.example/");
        if self.place == Place::ActiveInUnfocusedWindow {
            window = w.open();
            w.open_tab(&window, "https://there.example/");
        }
        let subject = if self.place == Place::Peek {
            w.act(Action::OpenPeek {
                window: window.clone(),
                url: PAGE.into(),
                source: Some(front.clone()),
            });
            w.state
                .shown_peek(window.as_str())
                .expect("a peek")
                .tab_id
                .clone()
        } else {
            w.open_tab(&window, PAGE)
        };
        match self.pinned {
            Pinned::No => {}
            Pinned::Row => {
                w.set_pin(&subject, Some(TabPin::Row));
            }
            Pinned::Group => {
                w.act(Action::GroupTabs {
                    tabs: vec![subject.clone()],
                    name: "Pinned".into(),
                    pinned: true,
                });
            }
        }
        if matches!(self.place, Place::HiddenSplit | Place::PaneBesideActive) {
            w.act(Action::SplitTabs {
                tabs: vec![beside.clone(), subject.clone()],
                orientation: Orientation::Horizontal,
            });
        }
        match self.place {
            Place::Hidden | Place::HiddenSplit => {
                w.act(Action::ActivateTab { tab: front });
            }
            Place::PaneBesideActive => {
                w.act(Action::ActivateTab { tab: beside });
            }
            Place::Active | Place::ActiveInUnfocusedWindow => {
                w.act(Action::ActivateTab {
                    tab: subject.clone(),
                });
            }
            Place::Peek => {}
        }
        if self.place == Place::ActiveInUnfocusedWindow {
            let focused = w
                .state
                .window_order
                .iter()
                .find(|id| **id != window)
                .cloned()
                .expect("the first window");
            w.act(Action::FocusWindow { window: focused });
        }
        w.act(Action::UpdatePage {
            tab: subject.clone(),
            update: PageUpdate {
                audible: Some(self.audible),
                in_use: Some(self.in_use),
                ..PageUpdate::default()
            },
        });
        (w, window, subject)
    }
}

type Path = (&'static str, fn(&mut World, &WindowId, &TabId));

fn through_store<T>(w: &mut World, run: impl FnOnce(&BrowserStore) -> T) -> T {
    let store = BrowserStore::in_memory(w.state.clone(), IdGen::with_launch("path"));
    let answer = run(&store);
    w.state = BrowserState::clone(&store.snapshot());
    answer
}

const AUTOMATIC_PATHS: [Path; 7] = [
    ("a live folder's completed tab", |w, _, tab| {
        through_store(w, |store| {
            store
                .close_unless_in_use(std::slice::from_ref(tab))
                .expect("the close runs");
        });
    }),
    ("an ended meeting's group", |w, _, tab| {
        let group = w.state.group_of(tab.as_str()).map(|g| g.id.clone());
        let group = group.or_else(|| {
            if w.state.in_pinned_container(tab.as_str()) {
                return None;
            }
            w.try_act(Action::CreateGroup {
                tabs: vec![tab.clone()],
                name: "Meeting".into(),
            })
            .ok()?
            .group
        });
        if let Some(group) = group {
            through_store(w, |store| {
                store
                    .close_group_unless_in_use(&group)
                    .expect("the close runs");
            });
        }
    }),
    ("the clean-up timer", |w, window, _| {
        let sweep = window_sweep(&w.state, window, 0, None, i64::MAX / 2);
        w.act(Action::CleanUpTabs { tabs: sweep.tabs });
    }),
    ("the clean-up suggestion", |w, window, _| {
        w.open_child(window, &w.active(window), PAGE, true);
        let tabs = candidates(&w.state, window, 0, i64::MAX / 2, None);
        w.act(Action::CleanUpTabs { tabs });
    }),
    ("a clean-up picked before the tab was used", |w, _, tab| {
        if !w.state.in_pinned_container(tab.as_str()) {
            w.act(Action::CleanUpTabs {
                tabs: vec![tab.clone()],
            });
        }
    }),
    ("Clear", |w, window, _| {
        w.open_child(
            window,
            &w.active(window),
            "https://clearable.example/",
            true,
        );
        w.act(Action::ClearUnpinned {
            window: window.clone(),
        });
    }),
    ("Close Duplicate Tabs", |w, window, _| {
        w.open_child(window, &w.active(window), PAGE, true);
        w.act(Action::CloseDuplicateTabs {
            window: window.clone(),
        });
    }),
];

#[test]
fn no_automatic_path_closes_a_tab_that_is_shown_in_use_or_pinned() {
    let cases = Case::all();
    assert_eq!(cases.len(), (5 * 3 + 1) * 32);
    for case in cases {
        let (built, window, tab) = case.build();
        assert_eq!(
            KeptOpen::of(&built.state).keeps(&tab),
            case.used(),
            "{case:?}"
        );
        let pinned = built.state.in_pinned_container(tab.as_str());
        if case.place == Place::Hidden {
            assert_eq!(pinned, case.pinned != Pinned::No, "{case:?}");
        }
        for (name, close) in AUTOMATIC_PATHS {
            let mut w = World::from_state(built.state.clone());
            w.ids = IdGen::with_launch("again");
            close(&mut w, &window, &tab);
            if case.used() || pinned {
                assert!(
                    w.state.tab(tab.as_str()).is_some(),
                    "{name} closed a tab it must keep: {case:?}"
                );
                assert_eq!(
                    w.state.split_of(tab.as_str()).map(|s| s.tab_ids().len()),
                    built
                        .state
                        .split_of(tab.as_str())
                        .map(|s| s.tab_ids().len()),
                    "{name} took a pane from a kept split: {case:?}"
                );
            }
            check_invariants(&w.state);
        }
    }
}

#[test]
fn a_tab_nobody_sees_or_uses_still_closes_on_every_automatic_path() {
    let idle = Case {
        place: Place::Hidden,
        pinned: Pinned::No,
        audible: false,
        in_use: TabUse::NONE,
    };
    let (built, window, tab) = idle.build();
    for (name, close) in AUTOMATIC_PATHS {
        let mut w = World::from_state(built.state.clone());
        w.ids = IdGen::with_launch("again");
        close(&mut w, &window, &tab);
        if name != "Close Duplicate Tabs" {
            assert!(
                w.state.tab(tab.as_str()).is_none(),
                "{name} left an unused tab open"
            );
        }
    }
}

#[test]
fn clear_keeps_every_pane_of_a_split_whose_hidden_pane_is_in_use() {
    let playing = Case {
        place: Place::HiddenSplit,
        pinned: Pinned::No,
        audible: false,
        in_use: TabUse::PICTURE_IN_PICTURE,
    };
    let (mut w, window, tab) = playing.build();
    let panes = w.state.split_of(tab.as_str()).expect("a split").tab_ids();
    assert_eq!(panes.len(), 2);
    w.act(Action::ClearUnpinned { window });
    assert_eq!(
        w.state.split_of(tab.as_str()).map(|s| s.tab_ids()),
        Some(panes)
    );
}

#[test]
fn a_tab_only_a_little_ardia_window_shows_is_shown() {
    let mut w = World::new();
    let window = w
        .act(Action::OpenWindow {
            kind: WindowKind::LittleArdia,
            profile: None,
            url: Some(PAGE.into()),
            frame: None,
        })
        .window
        .expect("a window");
    let tab = w.active(&window);
    assert!(KeptOpen::of(&w.state).keeps(&tab));
}
