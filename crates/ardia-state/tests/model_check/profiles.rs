use super::*;
use ardia_state::NewTab;
use ardia_state::actions::ProfileLane;
use ardia_state::saved_layout::SavedLayout;
use ardia_state::settings::SettingsPatch;

fn has_folder(s: &BrowserState) -> bool {
    s.tabs
        .values()
        .any(|t| t.pin.as_ref().and_then(TabPin::folder).is_some())
}

fn profile_moves(s: &BrowserState, a: &mut Vec<Action>) {
    let home = ProfileId::default_profile();
    if !s.profiles.contains_key(&home) {
        return;
    }
    if s.profiles.len() == 1 {
        a.push(create_profile());
        return;
    }
    let work = &s.profile_order[1];
    for p in [&home, work] {
        a.push(Action::DeleteProfile { profile: p.clone() });
    }
    if s.profiles[work].data_id.is_none() {
        a.push(Action::ShareProfileData {
            profile: work.clone(),
            with: home.clone(),
        });
    }
    let c = s.profiles[&home]
        .containers
        .iter()
        .find(|c| c.name == "Test");
    if let Some(c) = c {
        a.push(Action::DeleteContainer {
            profile: home.clone(),
            container: c.id.clone(),
        });
    } else {
        a.push(Action::CreateContainer {
            profile: home.clone(),
            name: "Test".into(),
            color: Default::default(),
            icon: None,
        });
    }
    for w in s.windows.values() {
        if w.profile_id == home {
            a.push(Action::SwitchProfile {
                window: w.id.clone(),
                profile: work.clone(),
            });
        }
        let tiles: Vec<_> = w
            .tab_ids
            .iter()
            .filter(|id| {
                s.tabs[*id].profile_id == home
                    && s.tabs[*id].pin.as_ref().is_some_and(TabPin::is_tile)
            })
            .collect();
        if let Some(&tab) = tiles.first() {
            if let Some(c) = c {
                a.push(Action::MoveTabToContainer {
                    tab: tab.clone(),
                    container: Some(c.id.clone()),
                });
            }
            if s.tabs[tab].pin.as_ref().and_then(TabPin::folder).is_some() {
                a.push(Action::LeaveTileFolder {
                    tabs: vec![tab.clone()],
                });
            } else if tiles.len() > 1 {
                a.push(Action::AddToTileFolder {
                    tabs: vec![tiles[1].clone()],
                    onto: tab.clone(),
                    before: None,
                });
            }
        }
        if let Some(g) = s
            .groups
            .values()
            .find(|g| g.window_id == w.id && g.profile_id == home)
        {
            a.push(Action::MoveGroupToProfile {
                group: g.id.clone(),
                profile: work.clone(),
                background: true,
                place: None,
            });
            let tabs = vec![g.tab_ids[0].clone()];
            a.push(Action::MoveTabsToProfile {
                tabs: tabs.clone(),
                profile: work.clone(),
                before: None,
                background: false,
            });
            a.push(Action::DropTabsInProfile {
                tabs,
                profile: work.clone(),
                before: None,
                lane: ProfileLane::Row,
            });
        }
    }
}

#[test]
fn profiles() {
    let mut w = seed(4);
    let ids = w.order(&w.state.window_order[0]);
    w.act(pin(&ids[0], Some(TabPin::TILE)));
    w.act(pin(&ids[1], Some(TabPin::TILE)));
    w.act(group(&ids[2..], true));
    w.act(open(WindowKind::Main));
    assert!(mirrored(&w.state));
    explore(
        "profiles",
        w,
        profile_moves,
        &[
            ("mirrored groups", |_, n| {
                mirrored(&n.s) && n.s.groups.len() > 1
            }),
            ("delete pinned profile", |m, n| {
                mirrored(&n.s)
                    && n.s.groups.len() > 1
                    && n.s.profiles.len() == 2
                    && m.next_state(
                        n,
                        Step::Apply(Box::new(Action::DeleteProfile {
                            profile: ProfileId::default_profile(),
                        })),
                    )
                    .is_some_and(|b| {
                        !b.s.profiles.contains_key(&ProfileId::default_profile())
                            && b.s.windows.len() == 2
                    })
            }),
            ("tile folder", |_, n| has_folder(&n.s)),
            ("container on pin", |_, n| {
                n.s.tabs
                    .values()
                    .any(|t| t.is_pinned() && t.container_id.is_some())
            }),
            ("shared", |_, n| {
                n.s.profiles.len() == 2
                    && n.s.engine_profile(&n.s.profile_order[0])
                        == n.s.engine_profile(&n.s.profile_order[1])
            }),
            ("moved group", |_, n| {
                n.s.groups
                    .values()
                    .any(|g| g.profile_id != ProfileId::default_profile())
            }),
        ],
        Some(5),
        3,
    );
}

fn lifecycle_moves(s: &BrowserState, a: &mut Vec<Action>) {
    if s.closed.tabs.len() + s.closed.windows.len() > 1 || s.tabs.len() > 5 {
        return;
    }
    for kind in [WindowKind::Incognito, WindowKind::LittleArdia] {
        if !s.windows.values().any(|w| w.kind == kind) {
            a.push(open(kind));
        }
    }
    for w in s.windows.values() {
        let window = w.id.clone();
        let tab = w.active_tab().unwrap();
        if w.kind == WindowKind::LittleArdia {
            a.push(Action::PromoteLittleArdia { window });
            a.push(close(tab, true));
            continue;
        }
        if w.chrome.peek.is_some() {
            a.push(Action::PromotePeek {
                window: window.clone(),
            });
            a.push(Action::PromotePeekBehind {
                window: window.clone(),
            });
            a.push(Action::ClosePeek {
                window: window.clone(),
            });
        } else if w.tab_ids.len() <= 2 {
            a.push(Action::OpenPeek {
                window: window.clone(),
                source: Some(w.tab_ids[0].clone()),
                url: "https://peek.test/".into(),
            });
        }
        if w.tab_ids.len() == 1 {
            a.push(Action::NewTab {
                window,
                tab: NewTab::default(),
            });
        } else {
            if let Some(previous) = w
                .tab_ids
                .iter()
                .find(|p| s.fresh_tab_returns_to(tab.as_str(), p.as_str()))
            {
                a.push(Action::CancelFreshTab {
                    tab: tab.clone(),
                    previous: previous.clone(),
                });
            }
            a.push(Action::ForgetTabs {
                tabs: vec![w.tab_ids[0].clone()],
            });
        }
        for last in [true, false] {
            a.push(close(tab, last));
        }
    }
}

#[test]
fn lifecycle() {
    explore(
        "lifecycle",
        seed(1),
        lifecycle_moves,
        &[
            ("private peek", |_, n| {
                n.s.windows
                    .values()
                    .any(|w| w.kind == WindowKind::Incognito && w.chrome.peek.is_some())
            }),
            ("little with private", |_, n| n.s.windows.len() == 3),
            ("background peek promoted", |_, n| {
                n.s.tabs
                    .values()
                    .any(|t| t.unseen && t.url.contains("peek.test") && !t.live.peek)
            }),
            ("foreground peek promoted", |_, n| {
                n.s.windows
                    .values()
                    .any(|w| n.s.tabs[w.active_tab().unwrap()].url.contains("peek.test"))
            }),
            ("little promoted", |_, n| {
                n.s.saved_windows().any(|w| {
                    w.tab_ids
                        .iter()
                        .filter(|id| n.s.tabs[*id].url.contains("a.test"))
                        .count()
                        == 2
                })
            }),
            ("all closed", |_, n| n.s.windows.is_empty()),
        ],
        Some(5),
        3,
    );
}

#[test]
fn layouts() {
    let mut w = seed(1);
    let window = w.state.window_order[0].clone();
    w.act(create_profile());
    for i in 0..3 {
        let id = w.open_tab(&window, &format!("https://pins.test/{i}"));
        w.act(pin(&id, Some(TabPin::Row)));
    }
    for url in ["https://a.test/", "https://a.test/2", "https://a.test/3"] {
        w.open_tab(&window, url);
    }
    let order = w.order(&window);
    w.act(split(&order[5..]));
    let layout = SavedLayout::of(&w.state, &window, None).unwrap();
    explore(
        "layouts",
        w,
        move |s, a| {
            if s.tabs.len() > 11 || s.closed.tabs.len() > 10 {
                return;
            }
            let window = s.window_order[0].clone();
            if !s.cleared.is_empty() {
                a.push(Action::UndoClear {
                    window: window.clone(),
                });
            }
            if s.tabs.len() > 3 {
                a.push(Action::ClearUnpinned {
                    window: window.clone(),
                });
                a.push(Action::CloseDuplicateTabs {
                    window: window.clone(),
                });
                a.push(Action::TidyTabs {
                    window: window.clone(),
                    profile: None,
                });
            }
            a.push(Action::TidyPins {
                window: window.clone(),
            });
            for close_others in [true, false] {
                a.push(Action::RestoreLayout {
                    window: window.clone(),
                    layout: Box::new(layout.clone()),
                    close_others,
                });
            }
            for (profile, after) in s.profile_order.iter().zip(["tabAbove", "tabBelow"]) {
                a.push(Action::UpdateSettings {
                    patch: SettingsPatch::new()
                        .set("defaultProfileId", profile.as_str())
                        .set("afterClosingTab", after),
                    from_sync: false,
                });
            }
        },
        &[
            ("clear", |_, n| !n.s.cleared.is_empty()),
            ("merged layout", |_, n| n.s.splits.len() > 1),
            ("tidied pins", |_, n| n.s.groups.values().any(|g| g.pinned)),
            ("settings", |_, n| {
                n.s.settings.default_profile_id != "default"
                    && n.s.settings.after_closing_tab
                        == ardia_state::settings::AfterClosingTab::TabBelow
            }),
            ("undo clear", |m, n| {
                !n.s.cleared.is_empty()
                    && m.next_state(
                        n,
                        Step::Apply(Box::new(Action::UndoClear {
                            window: n.s.window_order[0].clone(),
                        })),
                    )
                    .is_some_and(|b| b.s.tabs.len() > n.s.tabs.len())
            }),
            ("replace layout", |_, n| {
                matches!(
                    n.trace.last().map(AsRef::as_ref),
                    Some(Step::Apply(a)) if matches!(a.as_ref(), Action::RestoreLayout { close_others: true, .. })
                ) && n.s.splits.len() == 1
            }),
            ("duplicates closed", |_, n| {
                !n.s.closed.tabs.is_empty() && n.s.tabs.len() == 6
            }),
        ],
        Some(5),
        3,
    );
}
