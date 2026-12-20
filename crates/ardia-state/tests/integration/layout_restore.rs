use crate::common::{World, check_invariants, reloaded};
use ardia_state::actions::{Action, NewTab, Outcome};
use ardia_state::groups::GroupColor;
use ardia_state::ids::{ProfileId, TabId, WindowId};
use ardia_state::model::{Orientation, PageKind, TabPin};
use ardia_state::saved_layout::{
    LayoutFolder, LayoutGroup, LayoutPin, LayoutSlot, LayoutSplit, LayoutTab, MAX_LAYOUT_TABS,
    SavedLayout,
};
use ardia_state::windows::WindowKind;

fn page(site: &str) -> LayoutTab {
    LayoutTab {
        url: format!("https://{site}/"),
        title: format!("{site} title"),
        favicon: Some(format!("https://{site}/favicon.ico")),
        ..LayoutTab::default()
    }
}

fn pinned(site: &str, pin: LayoutPin) -> LayoutTab {
    LayoutTab {
        pin: Some(pin),
        pinned_url: Some(format!("https://{site}/")),
        ..page(site)
    }
}

fn grouped(site: &str, group: usize) -> LayoutTab {
    LayoutTab {
        group: Some(group),
        ..page(site)
    }
}

fn shape(mut layout: SavedLayout) -> SavedLayout {
    layout.window = None;
    layout.profile = None;
    for tab in &mut layout.tabs {
        tab.id = None;
        tab.pin_key = None;
        tab.profile = None;
    }
    for group in &mut layout.groups {
        group.id = None;
    }
    for folder in &mut layout.folders {
        folder.id = None;
    }
    for split in &mut layout.splits {
        split.id = None;
    }
    layout
}

fn restore(w: &mut World, window: &WindowId, layout: SavedLayout, close_others: bool) -> Outcome {
    w.act(Action::RestoreLayout {
        window: window.clone(),
        layout: Box::new(layout),
        close_others,
    })
}

fn pins(w: &World, window: &WindowId) -> Vec<TabId> {
    w.order(window)
        .into_iter()
        .filter(|t| w.state.in_pinned_container(t.as_str()))
        .collect()
}

fn whole_layout() -> SavedLayout {
    SavedLayout {
        tabs: vec![
            LayoutTab {
                folder: Some(0),
                ..pinned("mail.example", LayoutPin::Tile)
            },
            LayoutTab {
                folder: Some(0),
                ..pinned("chat.example", LayoutPin::Tile)
            },
            pinned("music.example", LayoutPin::Tile),
            pinned("docs.example", LayoutPin::Row),
            LayoutTab {
                pinned_url: Some("https://news.example/".into()),
                ..grouped("news.example", 0)
            },
            grouped("tracker.example", 1),
            grouped("spec-a.example", 2),
            grouped("spec-b.example", 2),
            page("search.example"),
            page("maps.example"),
        ],
        groups: vec![
            LayoutGroup {
                name: "Reading".into(),
                pinned: true,
                ..LayoutGroup::default()
            },
            LayoutGroup {
                name: "Work".into(),
                color: Some(GroupColor::Blue),
                icon: Some("🐜".into()),
                ..LayoutGroup::default()
            },
            LayoutGroup {
                name: "Specs".into(),
                collapsed: true,
                parent: Some(1),
                ..LayoutGroup::default()
            },
        ],
        folders: vec![LayoutFolder {
            id: None,
            name: "Inbox".into(),
        }],
        splits: vec![
            LayoutSplit {
                id: None,
                orientation: Orientation::Vertical,
                slots: vec![
                    LayoutSlot::Pane { size: 0.5, tab: 6 },
                    LayoutSlot::Pane { size: 0.5, tab: 7 },
                ],
            },
            LayoutSplit {
                id: None,
                orientation: Orientation::Horizontal,
                slots: vec![
                    LayoutSlot::Pane { size: 0.25, tab: 8 },
                    LayoutSlot::Pane { size: 0.75, tab: 9 },
                ],
            },
        ],
        active: Some(8),
        ..SavedLayout::default()
    }
}

#[test]
fn a_whole_layout_comes_back_in_one_step_and_reads_back_the_same() {
    let mut w = World::new();
    let win = w.open();
    let starter = w.order(&win);
    let layout = whole_layout();
    let outcome = restore(&mut w, &win, layout.clone(), true);
    let made = outcome.layout.expect("the restore reports what it made");
    assert_eq!(made.tabs.len(), layout.tabs.len());
    assert_eq!(made.groups.iter().flatten().count(), 3);
    assert_eq!(
        w.order(&win),
        made.tabs,
        "the window holds the layout in its order"
    );
    assert!(starter.iter().all(|t| !w.state.tabs.contains_key(t)));
    assert_eq!(w.active(&win), made.tabs[8]);
    assert_eq!(outcome.tab.as_ref(), Some(&made.tabs[8]));
    let read = SavedLayout::of(&w.state, &win, None).expect("the window's layout");
    assert_eq!(shape(read), shape(layout));
    check_invariants(&w.state);
    let back = reloaded(&w.state, w.now + 1);
    check_invariants(&back);
    assert_eq!(
        shape(SavedLayout::of(&back, &win, None).expect("the reloaded layout")),
        shape(whole_layout()),
        "the layout survives a relaunch"
    );
}

#[test]
fn restored_tabs_come_back_asleep_with_their_saved_titles_and_icons() {
    let mut w = World::new();
    let win = w.open();
    let made = restore(&mut w, &win, whole_layout(), true)
        .layout
        .expect("made")
        .tabs;
    for (id, spec) in made.iter().zip(whole_layout().tabs) {
        let tab = &w.state.tabs[id];
        assert_eq!(tab.page.kind, PageKind::Idle, "{} has no page yet", tab.url);
        assert!(!tab.page.has_page() && tab.page.navigation().is_none());
        assert_eq!(tab.url, spec.url);
        assert_eq!(tab.title, spec.title);
        assert_eq!(tab.favicon, spec.favicon);
    }
}

#[test]
fn a_layout_that_cannot_be_placed_changes_nothing() {
    let broken: Vec<(&str, SavedLayout)> = vec![
        ("no tabs", SavedLayout::default()),
        (
            "groups in a loop",
            SavedLayout {
                tabs: vec![page("a.example"), grouped("b.example", 0)],
                groups: vec![
                    LayoutGroup {
                        parent: Some(1),
                        ..LayoutGroup::default()
                    },
                    LayoutGroup {
                        parent: Some(0),
                        ..LayoutGroup::default()
                    },
                ],
                ..SavedLayout::default()
            },
        ),
        (
            "a missing group",
            SavedLayout {
                tabs: vec![page("a.example"), grouped("b.example", 3)],
                ..SavedLayout::default()
            },
        ),
        (
            "a missing parent",
            SavedLayout {
                tabs: vec![grouped("a.example", 0)],
                groups: vec![LayoutGroup {
                    parent: Some(4),
                    ..LayoutGroup::default()
                }],
                ..SavedLayout::default()
            },
        ),
        (
            "a tile in a group",
            SavedLayout {
                tabs: vec![LayoutTab {
                    group: Some(0),
                    ..pinned("a.example", LayoutPin::Tile)
                }],
                groups: vec![LayoutGroup::default()],
                ..SavedLayout::default()
            },
        ),
        (
            "a pinned row in an unpinned group",
            SavedLayout {
                tabs: vec![LayoutTab {
                    group: Some(0),
                    ..pinned("a.example", LayoutPin::Row)
                }],
                groups: vec![LayoutGroup::default()],
                ..SavedLayout::default()
            },
        ),
        (
            "a row in a folder",
            SavedLayout {
                tabs: vec![LayoutTab {
                    folder: Some(0),
                    ..pinned("a.example", LayoutPin::Row)
                }],
                folders: vec![LayoutFolder::default()],
                ..SavedLayout::default()
            },
        ),
        (
            "a split of one",
            SavedLayout {
                tabs: vec![page("a.example"), page("b.example")],
                splits: vec![LayoutSplit {
                    id: None,
                    orientation: Orientation::Horizontal,
                    slots: vec![LayoutSlot::Pane { size: 1.0, tab: 0 }],
                }],
                ..SavedLayout::default()
            },
        ),
        (
            "a split of a missing tab",
            SavedLayout {
                tabs: vec![page("a.example"), page("b.example")],
                splits: vec![LayoutSplit {
                    id: None,
                    orientation: Orientation::Horizontal,
                    slots: vec![
                        LayoutSlot::Pane { size: 0.5, tab: 0 },
                        LayoutSlot::Pane { size: 0.5, tab: 9 },
                    ],
                }],
                ..SavedLayout::default()
            },
        ),
        (
            "a tab in two splits",
            SavedLayout {
                tabs: vec![page("a.example"), page("b.example"), page("c.example")],
                splits: vec![
                    LayoutSplit {
                        id: None,
                        orientation: Orientation::Horizontal,
                        slots: vec![
                            LayoutSlot::Pane { size: 0.5, tab: 0 },
                            LayoutSlot::Pane { size: 0.5, tab: 1 },
                        ],
                    },
                    LayoutSplit {
                        id: None,
                        orientation: Orientation::Vertical,
                        slots: vec![
                            LayoutSlot::Pane { size: 0.5, tab: 1 },
                            LayoutSlot::Pane { size: 0.5, tab: 2 },
                        ],
                    },
                ],
                ..SavedLayout::default()
            },
        ),
        (
            "a profile that doesn't exist",
            SavedLayout {
                tabs: vec![LayoutTab {
                    profile: Some(ProfileId::new("nobody")),
                    ..page("a.example")
                }],
                ..SavedLayout::default()
            },
        ),
        (
            "a pinned group inside an unpinned one",
            SavedLayout {
                tabs: vec![grouped("a.example", 1)],
                groups: vec![
                    LayoutGroup::default(),
                    LayoutGroup {
                        parent: Some(0),
                        pinned: true,
                        ..LayoutGroup::default()
                    },
                ],
                ..SavedLayout::default()
            },
        ),
        (
            "a container the profile doesn't have",
            SavedLayout {
                tabs: vec![LayoutTab {
                    container: Some("ctr-nowhere".into()),
                    ..page("a.example")
                }],
                ..SavedLayout::default()
            },
        ),
        (
            "a front tab past the end",
            SavedLayout {
                tabs: vec![page("a.example")],
                active: Some(1),
                ..SavedLayout::default()
            },
        ),
        (
            "too many tabs",
            SavedLayout {
                tabs: vec![page("a.example"); MAX_LAYOUT_TABS + 1],
                ..SavedLayout::default()
            },
        ),
    ];
    for (what, layout) in broken {
        let mut w = World::new();
        let win = w.open();
        w.open_tab(&win, "kept.example");
        let before = w.state.session_json();
        for close_others in [false, true] {
            let refused = w.try_act(Action::RestoreLayout {
                window: win.clone(),
                layout: Box::new(layout.clone()),
                close_others,
            });
            assert!(refused.is_err(), "{what} is refused");
            assert_eq!(w.state.session_json(), before, "{what} changed nothing");
        }
    }
}

#[test]
fn pins_already_in_the_window_are_reused_instead_of_doubled() {
    let mut w = World::new();
    let win = w.open();
    let tile = w.open_tab(&win, "a.example");
    let row = w.open_tab(&win, "b.example");
    let plain = w.open_tab(&win, "c.example");
    w.set_pin(&tile, Some(TabPin::TILE));
    w.set_pin(&row, Some(TabPin::Row));
    let saved = SavedLayout::of(&w.state, &win, None).expect("saved");
    let before = pins(&w, &win);
    restore(&mut w, &win, saved.clone(), true);
    assert_eq!(pins(&w, &win), before, "the same pins, not copies");
    assert!(!w.state.tabs.contains_key(&plain));
    assert!(
        w.state
            .closed
            .tabs
            .iter()
            .any(|c| c.tab_id.as_ref() == Some(&plain)),
        "a replaced tab can be reopened from recently closed"
    );
    restore(&mut w, &win, saved, false);
    assert_eq!(pins(&w, &win), before);
    assert_eq!(
        w.urls(&win)
            .iter()
            .filter(|u| u.contains("c.example"))
            .count(),
        2,
        "unpinned tabs are added alongside without closing others"
    );
    check_invariants(&w.state);
}

#[test]
fn a_layout_saved_in_one_window_reuses_the_pins_mirrored_into_another() {
    let mut w = World::new();
    let first = w.open();
    let tile = w.open_tab(&first, "a.example");
    w.set_pin(&tile, Some(TabPin::TILE));
    w.open_tab(&first, "b.example");
    let second = w.open();
    let mirrored = pins(&w, &second);
    assert_eq!(mirrored.len(), 1, "the pin shows in every window");
    let saved = SavedLayout::of(&w.state, &first, None).expect("saved");
    restore(&mut w, &second, saved, true);
    assert_eq!(pins(&w, &second), mirrored);
    assert_eq!(pins(&w, &first).len(), 1);
    check_invariants(&w.state);
}

#[test]
fn a_pin_in_a_pinned_group_is_reused_only_by_a_grouped_entry() {
    let mut w = World::new();
    let first = w.open();
    let member = w.open_tab(&first, "a.example");
    w.set_pin(&member, Some(TabPin::Row));
    w.act(Action::CreateGroup {
        tabs: vec![member.clone()],
        name: "Pinned".into(),
    });
    let second = w.open();
    let mirrored = pins(&w, &second);
    assert_eq!(mirrored.len(), 1, "the pinned group shows in every window");
    let key = w.state.tabs[&mirrored[0]].pin_key().to_owned();
    let groups_before = w.state.groups.len();
    let made = restore(
        &mut w,
        &second,
        SavedLayout {
            tabs: vec![LayoutTab {
                pin_key: Some(key),
                ..pinned("b.example", LayoutPin::Tile)
            }],
            ..SavedLayout::default()
        },
        false,
    )
    .layout
    .expect("restored");
    check_invariants(&w.state);
    assert!(
        !made.tabs.contains(&mirrored[0]),
        "a grouped pin isn't pulled out of its group to stand in for a tile"
    );
    assert_eq!(w.state.groups.len(), groups_before);
    assert!(w.state.group_of(mirrored[0].as_str()).is_some());
    assert!(w.state.group_of(member.as_str()).is_some());
}

#[test]
fn private_windows_take_plain_tabs_but_no_pins() {
    let mut w = World::new();
    w.open();
    let private = w
        .act(Action::OpenWindow {
            kind: WindowKind::Incognito,
            profile: None,
            url: None,
            frame: None,
        })
        .window
        .expect("a private window");
    let with_pin = SavedLayout {
        tabs: vec![pinned("a.example", LayoutPin::Tile)],
        ..SavedLayout::default()
    };
    let before = w.state.session_json();
    assert!(
        w.try_act(Action::RestoreLayout {
            window: private.clone(),
            layout: Box::new(with_pin),
            close_others: false,
        })
        .is_err()
    );
    assert_eq!(w.state.session_json(), before);
    let made = restore(
        &mut w,
        &private,
        SavedLayout {
            tabs: vec![page("a.example"), page("b.example")],
            ..SavedLayout::default()
        },
        false,
    )
    .layout
    .expect("made")
    .tabs;
    assert!(
        made.iter()
            .all(|t| w.state.tabs[t].profile_id.is_incognito())
    );
    check_invariants(&w.state);
}

#[test]
fn closing_others_leaves_the_window_s_other_profiles_alone() {
    let mut w = World::new();
    let win = w.open();
    let other = w.create_profile("Other");
    let elsewhere = w
        .act(Action::NewTab {
            window: win.clone(),
            tab: NewTab {
                url: Some("https://other.example/".into()),
                profile: Some(other.clone()),
                background: true,
                ..NewTab::default()
            },
        })
        .tab
        .expect("a tab");
    assert_eq!(w.state.tabs[&elsewhere].profile_id, other);
    restore(
        &mut w,
        &win,
        SavedLayout {
            tabs: vec![page("a.example")],
            ..SavedLayout::default()
        },
        true,
    );
    assert!(w.state.tabs.contains_key(&elsewhere));
    check_invariants(&w.state);
}

fn folder_names(w: &World, window: &WindowId) -> Vec<(String, String)> {
    w.order(window)
        .iter()
        .filter_map(|t| match &w.state.tabs[t].pin {
            Some(TabPin::Tile {
                folder: Some(folder),
            }) => Some((folder.id.clone(), folder.name.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn restoring_a_folder_s_old_name_renames_the_whole_folder() {
    let mut w = World::new();
    let win = w.open();
    let tile = |w: &mut World, site: &str| {
        let tab = w.open_tab(&win, site);
        w.set_pin(&tab, Some(TabPin::TILE));
        tab
    };
    let tiles = [tile(&mut w, "a.example"), tile(&mut w, "b.example")];
    w.act(Action::AddToTileFolder {
        tabs: vec![tiles[1].clone()],
        onto: tiles[0].clone(),
        before: None,
    });
    let folder = folder_names(&w, &win)[0].0.clone();
    w.act(Action::RenameTileFolder {
        window: win.clone(),
        folder: folder.clone(),
        name: "Work".into(),
    });
    let saved = SavedLayout::of(&w.state, &win, None).expect("saved");
    w.act(Action::RenameTileFolder {
        window: win.clone(),
        folder: folder.clone(),
        name: "Jobs".into(),
    });
    let added_later = tile(&mut w, "c.example");
    w.act(Action::AddToTileFolder {
        tabs: vec![added_later],
        onto: tiles[0].clone(),
        before: None,
    });
    let stamp_before = w
        .state
        .tabs
        .values()
        .find_map(|t| match &t.pin {
            Some(TabPin::Tile { folder: Some(f) }) if f.id == folder => f.renamed_at,
            _ => None,
        })
        .expect("a stamp");
    restore(&mut w, &win, saved, false);
    check_invariants(&w.state);
    let names = folder_names(&w, &win);
    assert_eq!(names.len(), 3, "{names:?}");
    assert!(
        names
            .iter()
            .all(|(id, name)| *id == folder && name == "Work"),
        "every tile of the folder takes the restored name: {names:?}"
    );
    assert!(w.state.tabs.values().all(|t| match &t.pin {
        Some(TabPin::Tile { folder: Some(f) }) if f.id == folder =>
            f.renamed_at > Some(stamp_before),
        _ => true,
    }));
}

#[test]
fn a_restored_pinned_group_keeps_its_identity_in_every_window() {
    let mut w = World::new();
    let first = w.open();
    let member = w.open_tab(&first, "a.example");
    w.set_pin(&member, Some(TabPin::Row));
    w.act(Action::CreateGroup {
        tabs: vec![member],
        name: "Pinned".into(),
    });
    w.open_tab(&first, "b.example");
    let second = w.open();
    let group_in = |w: &World, window: &WindowId| {
        w.state
            .groups
            .values()
            .find(|g| g.window_id == *window && g.pinned)
            .map(|g| (g.id.clone(), g.pin_key().to_owned()))
            .expect("a pinned group")
    };
    let (first_group, key) = group_in(&w, &first);
    let (second_group, second_key) = group_in(&w, &second);
    assert_eq!(key, second_key, "the mirror shares the key");
    let saved = SavedLayout::of(&w.state, &first, None).expect("saved");
    let made = restore(&mut w, &first, saved, true)
        .layout
        .expect("restored");
    check_invariants(&w.state);
    assert_eq!(made.groups, vec![Some(first_group.clone())]);
    assert_eq!(group_in(&w, &first), (first_group, key.clone()));
    assert_eq!(group_in(&w, &second), (second_group, key));
}

fn pin_count(w: &World, window: &WindowId) -> usize {
    pins(w, window).len()
}

#[test]
fn restoring_the_same_layout_twice_reuses_the_pin_it_recreated() {
    let mut w = World::new();
    let win = w.open();
    let tile = w.open_tab(&win, "a.example");
    w.set_pin(&tile, Some(TabPin::TILE));
    w.open_tab(&win, "b.example");
    let saved = SavedLayout::of(&w.state, &win, None).expect("saved");
    w.set_pin(&tile, None);
    w.close(&[&tile]);
    assert_eq!(pin_count(&w, &win), 0);
    restore(&mut w, &win, saved.clone(), true);
    assert_eq!(pin_count(&w, &win), 1);
    restore(&mut w, &win, saved, true);
    assert_eq!(
        pin_count(&w, &win),
        1,
        "the recreated pin is reused, not doubled"
    );
    check_invariants(&w.state);
}

#[test]
fn a_reused_pin_without_a_named_home_takes_the_layout_url() {
    let mut w = World::new();
    let win = w.open();
    let tile = w.open_tab(&win, "a.example");
    w.set_pin(&tile, Some(TabPin::TILE));
    w.act(Action::Navigate {
        tab: tile.clone(),
        input: "https://elsewhere.example/".into(),
    });
    let key = w.state.tabs[&tile].pin_key().to_owned();
    restore(
        &mut w,
        &win,
        SavedLayout {
            tabs: vec![LayoutTab {
                pin_key: Some(key),
                pin: Some(LayoutPin::Tile),
                ..page("home.example")
            }],
            ..SavedLayout::default()
        },
        false,
    );
    assert_eq!(
        w.state.tabs[&tile].pinned_url.as_deref(),
        Some("https://home.example/")
    );
    check_invariants(&w.state);
}

#[test]
fn a_reused_sleeping_pin_drops_its_saved_page_when_its_address_changes() {
    let wake_for = |w: &mut World, url: &str| {
        let win = w.open();
        let tile = w.open_tab(&win, "https://a.example/");
        w.set_pin(&tile, Some(TabPin::TILE));
        w.open_tab(&win, "https://b.example/");
        w.act(Action::SleepTabs {
            tabs: vec![tile.clone()],
        });
        assert_eq!(w.state.tabs[&tile].page.kind, PageKind::Asleep);
        {
            let tabs = std::sync::Arc::make_mut(&mut w.state.tabs);
            let tab = std::sync::Arc::make_mut(tabs.get_mut(&tile).expect("the tile"));
            tab.page.wake = Some(format!("restore:{tile}"));
        }
        let key = w.state.tabs[&tile].pin_key().to_owned();
        let current = w.state.tabs[&tile].url.clone();
        let url = if url.is_empty() {
            current
        } else {
            url.to_owned()
        };
        restore(
            w,
            &win,
            SavedLayout {
                tabs: vec![LayoutTab {
                    pin_key: Some(key),
                    pin: Some(LayoutPin::Tile),
                    url,
                    ..LayoutTab::default()
                }],
                ..SavedLayout::default()
            },
            false,
        );
        w.state.tabs[&tile]
            .page
            .pending_restore()
            .map(str::to_owned)
    };
    let mut w = World::new();
    assert_eq!(wake_for(&mut w, "https://other.example/"), None);
    let mut w = World::new();
    assert!(
        wake_for(&mut w, "").is_some(),
        "the same address keeps its saved page"
    );
}

#[test]
fn a_restored_blank_front_tab_stays_the_only_tab_after_closing_others() {
    let mut w = World::new();
    let win = w.open();
    w.set_setting("newTabOpens", "commandBar");
    w.open_tab(&win, "https://a.example/");
    let made = restore(
        &mut w,
        &win,
        SavedLayout {
            tabs: vec![LayoutTab::default()],
            active: Some(0),
            ..SavedLayout::default()
        },
        true,
    )
    .layout
    .expect("restored");
    check_invariants(&w.state);
    assert_eq!(w.order(&win), made.tabs, "no second blank is opened");
    assert_eq!(w.active(&win), made.tabs[0]);
}

#[test]
fn a_pinned_group_restored_into_another_window_keeps_that_window_s_mirror() {
    let mut w = World::new();
    let first = w.open();
    let member = w.open_tab(&first, "a.example");
    w.set_pin(&member, Some(TabPin::Row));
    w.act(Action::CreateGroup {
        tabs: vec![member],
        name: "Pinned".into(),
    });
    w.open_tab(&first, "b.example");
    let second = w.open();
    let group_in = |w: &World, window: &WindowId| {
        w.state
            .groups
            .values()
            .find(|g| g.window_id == *window && g.pinned)
            .map(|g| (g.id.clone(), g.pin_key().to_owned()))
            .expect("a pinned group")
    };
    let before_first = group_in(&w, &first);
    let before_second = group_in(&w, &second);
    let saved = SavedLayout::of(&w.state, &first, None).expect("saved");
    restore(&mut w, &second, saved, true);
    check_invariants(&w.state);
    assert_eq!(group_in(&w, &second), before_second);
    assert_eq!(group_in(&w, &first), before_first);
}

#[test]
fn a_tab_s_container_and_custom_title_come_back() {
    let mut w = World::new();
    let first = w.open();
    let tab = w.open_tab(&first, "a.example");
    let profile = w.default_profile();
    let container = w.state.profiles[&profile].containers[0].id.clone();
    w.act(Action::MoveTabToContainer {
        tab,
        container: Some(container.clone()),
    });
    let tab = w
        .order(&first)
        .into_iter()
        .find(|t| w.state.tabs[t].container_id.as_ref() == Some(&container))
        .expect("the tab in its container");
    w.act(Action::RenameTab {
        tab,
        title: Some("Quarterly".into()),
    });
    let saved = SavedLayout::of(&w.state, &first, None).expect("saved");
    let second = w.open();
    let made = restore(&mut w, &second, saved, true)
        .layout
        .expect("restored");
    check_invariants(&w.state);
    let back = made
        .tabs
        .iter()
        .map(|t| &w.state.tabs[t])
        .find(|t| t.url.contains("a.example"))
        .expect("the restored tab");
    assert_eq!(back.container_id.as_ref(), Some(&container));
    assert_eq!(back.custom_title.as_deref(), Some("Quarterly"));
}

#[test]
fn reusing_one_pin_of_an_automatic_pinned_group_is_refused_and_changes_nothing() {
    let mut w = World::new();
    let win = w.open();
    w.set_setting("cmdClickCreatesTabGroup", true);
    let opener = w.open_tab(&win, "https://a.example/");
    let child = w.open_child(&win, &opener, "https://b.example/", true);
    let group = w
        .state
        .group_of(child.as_str())
        .expect("an automatic group")
        .clone();
    assert!(group.auto_ungroup);
    w.act(Action::UpdateGroup {
        group: group.id.clone(),
        patch: ardia_state::actions::GroupPatch {
            pinned: Some(true),
            ..Default::default()
        },
    });
    let before = w.state.session_json();
    let key = w.state.tabs[&child].pin_key().to_owned();
    let refused = w.try_act(Action::RestoreLayout {
        window: win.clone(),
        layout: Box::new(SavedLayout {
            tabs: vec![LayoutTab {
                pin_key: Some(key),
                group: Some(0),
                ..page("b.example")
            }],
            groups: vec![LayoutGroup {
                pinned: true,
                ..LayoutGroup::default()
            }],
            ..SavedLayout::default()
        }),
        close_others: false,
    });
    assert!(
        refused.as_ref().err().is_some_and(|e| e
            .to_string()
            .starts_with("tabs[0]: reuses only part of a pinned group")),
        "{refused:?}"
    );
    assert_eq!(w.state.session_json(), before);
    assert!(w.state.in_pinned_container(opener.as_str()));
}

#[test]
fn a_restored_pin_answers_with_the_tab_that_holds_its_page_here() {
    let mut w = World::new();
    let first = w.open();
    let tile = w.open_tab(&first, "https://a.example/");
    w.set_pin(&tile, Some(TabPin::TILE));
    w.act(Action::ActivateTab { tab: tile.clone() });
    let second = w.open();
    w.open_tab(&second, "https://b.example/");
    let mirror = pins(&w, &second)[0].clone();
    assert!(!w.state.tabs[&mirror].page.has_page());
    let key = w.state.tabs[&tile].pin_key().to_owned();
    let made = restore(
        &mut w,
        &second,
        SavedLayout {
            tabs: vec![LayoutTab {
                pin_key: Some(key),
                pin: Some(LayoutPin::Tile),
                ..page("a.example")
            }],
            active: Some(0),
            ..SavedLayout::default()
        },
        false,
    );
    check_invariants(&w.state);
    let front = made.tab.expect("a front tab");
    assert_eq!(w.state.tabs[&front].window_id, second);
    assert_eq!(made.layout.expect("restored").tabs, vec![front.clone()]);
    assert_eq!(w.active(&second), front);
}

#[test]
fn a_loaded_pin_in_another_container_is_refused() {
    let mut w = World::new();
    let win = w.open();
    let tile = w.open_tab(&win, "https://a.example/");
    w.set_pin(&tile, Some(TabPin::TILE));
    w.act(Action::ActivateTab { tab: tile.clone() });
    assert!(w.state.tabs[&tile].page.has_page());
    let profile = w.default_profile();
    let work = w.state.profiles[&profile].containers[0].id.clone();
    let before = w.state.session_json();
    let key = w.state.tabs[&tile].pin_key().to_owned();
    let refused = w.try_act(Action::RestoreLayout {
        window: win.clone(),
        layout: Box::new(SavedLayout {
            tabs: vec![LayoutTab {
                pin_key: Some(key),
                pin: Some(LayoutPin::Tile),
                container: Some(work),
                ..page("a.example")
            }],
            ..SavedLayout::default()
        }),
        close_others: false,
    });
    assert!(
        refused
            .as_ref()
            .err()
            .is_some_and(|e| e.to_string().starts_with("tabs[0].container")),
        "{refused:?}"
    );
    assert_eq!(w.state.session_json(), before);
}

#[test]
fn a_folder_id_from_another_profile_is_not_reused() {
    let mut w = World::new();
    let win = w.open();
    let tiles: Vec<TabId> = ["https://a.example/", "https://b.example/"]
        .iter()
        .map(|url| {
            let tab = w.open_tab(&win, url);
            w.set_pin(&tab, Some(TabPin::TILE));
            tab
        })
        .collect();
    w.act(Action::AddToTileFolder {
        tabs: vec![tiles[1].clone()],
        onto: tiles[0].clone(),
        before: None,
    });
    let folder = folder_names(&w, &win)[0].clone();
    w.act(Action::CreateProfile {
        name: "Other".into(),
        color: None,
        icon: None,
    });
    let other = w
        .state
        .profile_order
        .iter()
        .find(|p| **p != w.default_profile())
        .cloned()
        .expect("another profile");
    restore(
        &mut w,
        &win,
        SavedLayout {
            tabs: vec![LayoutTab {
                profile: Some(other.clone()),
                folder: Some(0),
                ..pinned("c.example", LayoutPin::Tile)
            }],
            folders: vec![LayoutFolder {
                id: Some(folder.0.clone()),
                name: "Elsewhere".into(),
            }],
            ..SavedLayout::default()
        },
        false,
    );
    check_invariants(&w.state);
    for tile in &tiles {
        match &w.state.tabs[tile].pin {
            Some(TabPin::Tile { folder: Some(kept) }) => {
                assert_eq!((kept.id.clone(), kept.name.clone()), folder)
            }
            other => panic!("{tile} left its folder: {other:?}"),
        }
    }
    let placed = w
        .state
        .tabs
        .values()
        .find(|t| t.profile_id == other && t.url.contains("c.example"))
        .expect("the other profile's tile");
    match &placed.pin {
        Some(TabPin::Tile { folder: Some(made) }) => assert_ne!(made.id, folder.0),
        other => panic!("the tile has no folder: {other:?}"),
    }
}

#[test]
fn a_named_group_keeps_its_id_ahead_of_a_membership_match() {
    let mut w = World::new();
    let win = w.open();
    let member = w.open_tab(&win, "https://a.example/");
    w.set_pin(&member, Some(TabPin::Row));
    w.act(Action::CreateGroup {
        tabs: vec![member.clone()],
        name: "Pinned".into(),
    });
    let named = w
        .state
        .group_of(member.as_str())
        .map(|g| g.id.clone())
        .expect("the pinned group");
    let key = w.state.tabs[&member].pin_key().to_owned();
    let made = restore(
        &mut w,
        &win,
        SavedLayout {
            tabs: vec![
                LayoutTab {
                    pin_key: Some(key),
                    group: Some(0),
                    ..page("a.example")
                },
                grouped("b.example", 1),
            ],
            groups: vec![
                LayoutGroup {
                    pinned: true,
                    ..LayoutGroup::default()
                },
                LayoutGroup {
                    id: Some(named.clone()),
                    pinned: true,
                    ..LayoutGroup::default()
                },
            ],
            ..SavedLayout::default()
        },
        false,
    )
    .layout
    .expect("restored");
    check_invariants(&w.state);
    assert_eq!(made.groups[1], Some(named.clone()));
    assert_ne!(made.groups[0], Some(named));
}

#[test]
fn state_refusals_name_the_entry() {
    let mut w = World::new();
    let win = w.open();
    let refusal = |w: &mut World, layout: SavedLayout| {
        w.try_act(Action::RestoreLayout {
            window: win.clone(),
            layout: Box::new(layout),
            close_others: false,
        })
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default()
    };
    let tile_in_group = refusal(
        &mut w,
        SavedLayout {
            tabs: vec![
                page("a.example"),
                LayoutTab {
                    group: Some(0),
                    ..pinned("b.example", LayoutPin::Tile)
                },
            ],
            groups: vec![LayoutGroup::default()],
            ..SavedLayout::default()
        },
    );
    assert_eq!(tile_in_group, "tabs[1]: a pinned tile can't sit in a group");
    let missing_container = refusal(
        &mut w,
        SavedLayout {
            tabs: vec![
                page("a.example"),
                LayoutTab {
                    container: Some("ctr-nowhere".into()),
                    ..page("b.example")
                },
            ],
            ..SavedLayout::default()
        },
    );
    assert!(
        missing_container.starts_with("tabs[1].container"),
        "{missing_container}"
    );
    let shared_pane = refusal(
        &mut w,
        SavedLayout {
            tabs: vec![page("a.example"), page("b.example"), page("c.example")],
            splits: vec![
                LayoutSplit {
                    id: None,
                    orientation: Orientation::Horizontal,
                    slots: vec![
                        LayoutSlot::Pane { size: 0.5, tab: 0 },
                        LayoutSlot::Pane { size: 0.5, tab: 1 },
                    ],
                },
                LayoutSplit {
                    id: None,
                    orientation: Orientation::Horizontal,
                    slots: vec![
                        LayoutSlot::Pane { size: 0.5, tab: 1 },
                        LayoutSlot::Pane { size: 0.5, tab: 2 },
                    ],
                },
            ],
            ..SavedLayout::default()
        },
    );
    assert_eq!(shared_pane, "splits[1]: a tab sits in one split at most");
}

#[test]
fn a_split_of_a_loose_tab_and_a_tab_from_the_middle_of_a_group_keeps_the_group_whole() {
    for (tabs, nested, pairs, whole_groups) in [
        (
            vec![
                ("a", None),
                ("b", None),
                ("x", Some(0)),
                ("c", Some(0)),
                ("s", Some(0)),
            ],
            true,
            vec![(0, 3)],
            vec![vec![2, 3, 4]],
        ),
        (
            vec![
                ("a", None),
                ("b", None),
                ("z", Some(0)),
                ("c", Some(1)),
                ("d", Some(1)),
            ],
            true,
            vec![(0, 3)],
            vec![vec![2, 3, 4], vec![3, 4]],
        ),
        (
            vec![
                ("a", None),
                ("b", None),
                ("g1", Some(0)),
                ("c", Some(0)),
                ("g3", Some(0)),
            ],
            true,
            vec![(0, 2), (1, 3)],
            vec![vec![2, 3, 4]],
        ),
        (
            vec![("a", None), ("b", None), ("c", Some(1)), ("s", Some(0))],
            true,
            vec![(0, 2)],
            vec![vec![2, 3]],
        ),
        (
            vec![
                ("a", None),
                ("b", None),
                ("c", Some(1)),
                ("d", Some(1)),
                ("o", Some(0)),
            ],
            true,
            vec![(0, 2), (1, 3)],
            vec![vec![2, 3]],
        ),
    ] {
        let mut w = World::new();
        let win = w.open();
        let mut groups = vec![LayoutGroup::default()];
        if tabs.iter().any(|&(_, group)| group == Some(1)) {
            groups.push(LayoutGroup {
                parent: nested.then_some(0),
                ..LayoutGroup::default()
            });
        }
        let tabs: Vec<LayoutTab> = tabs
            .into_iter()
            .map(|(name, group)| {
                let site = format!("{name}.example");
                group.map_or_else(|| page(&site), |group| grouped(&site, group))
            })
            .collect();
        let layout = SavedLayout {
            tabs,
            groups,
            splits: pairs
                .iter()
                .map(|&(a, b)| LayoutSplit {
                    id: None,
                    orientation: Orientation::Horizontal,
                    slots: vec![
                        LayoutSlot::Pane { size: 0.5, tab: a },
                        LayoutSlot::Pane { size: 0.5, tab: b },
                    ],
                })
                .collect(),
            ..SavedLayout::default()
        };
        let made = restore(&mut w, &win, layout, false)
            .layout
            .expect("restored");
        check_invariants(&w.state);
        let order = w.order(&win);
        let position = |i: usize| {
            order
                .iter()
                .position(|id| id == &made.tabs[i])
                .expect("tab")
        };
        for (a, b) in pairs {
            assert_eq!(position(a).abs_diff(position(b)), 1);
        }
        for group in whole_groups {
            let mut spots: Vec<_> = group.into_iter().map(position).collect();
            spots.sort_unstable();
            assert!(
                spots.windows(2).all(|pair| pair[1] == pair[0] + 1),
                "{spots:?}"
            );
        }
    }
}

#[test]
fn reordering_again_leaves_splits_on_two_groups_where_they_are() {
    let mut w = World::new();
    let win = w.open();
    let mut tabs = vec![pinned("pin.example", LayoutPin::Row)];
    for (name, group) in [
        ("p", Some(0)),
        ("q", Some(0)),
        ("r", Some(1)),
        ("s", Some(1)),
        ("t", Some(1)),
        ("a", None),
        ("b", None),
    ] {
        let site = format!("{name}.example");
        tabs.push(group.map_or_else(|| page(&site), |group| grouped(&site, group)));
    }
    let layout = SavedLayout {
        tabs,
        groups: vec![LayoutGroup::default(), LayoutGroup::default()],
        splits: [(1, 3), (2, 6), (4, 7)]
            .iter()
            .map(|&(a, b)| LayoutSplit {
                id: None,
                orientation: Orientation::Horizontal,
                slots: vec![
                    LayoutSlot::Pane { size: 0.5, tab: a },
                    LayoutSlot::Pane { size: 0.5, tab: b },
                ],
            })
            .collect(),
        ..SavedLayout::default()
    };
    let made = restore(&mut w, &win, layout, true)
        .layout
        .expect("restored");
    w.act(Action::ArrangeTabs {
        window: win.clone(),
        tabs: [3, 1, 2, 6, 5, 4, 7]
            .iter()
            .map(|&i| made.tabs[i].clone())
            .collect(),
        moved: Vec::new(),
    });
    let arranged = w.order(&win);
    for _ in 0..3 {
        w.act(Action::SetPin {
            tab: made.tabs[0].clone(),
            pin: Some(TabPin::Row),
        });
        check_invariants(&w.state);
        assert_eq!(w.order(&win), arranged);
    }
}
