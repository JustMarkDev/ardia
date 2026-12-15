use super::*;

pub(super) fn film_a_new_tab_opening_next_to_the_current_one() {
    let mut tabs: Vec<TabId> = Vec::new();
    let mut shot = Shot::open(|host, window| tabs = titled_tabs(host, window, 9));
    shot.act(Action::ActivateTab {
        tab: tabs[3].clone(),
    });
    let window = shot.window.clone();
    roll(
        &mut shot,
        Film {
            name: "new-tab-insert",
            lead: None,
            act: Action::NewTab {
                window,
                tab: NewTab::default(),
            },
            frames: 14,
            width: 200,
            height: 560,
        },
    );
}

pub(super) fn film_a_new_tab_opening_above_the_new_tab_row() {
    for appearance in ["dark", "light"] {
        let mut tabs: Vec<TabId> = Vec::new();
        let mut shot = Shot::open(|host, window| tabs = titled_tabs(host, window, 6));
        shot.act(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("newTabPosition", "bottom")
                .set("appearance", appearance),
            from_sync: false,
        });
        shot.act(Action::ActivateTab {
            tab: tabs[5].clone(),
        });
        let window = shot.window.clone();
        roll(
            &mut shot,
            Film {
                name: if appearance == "dark" {
                    "new-tab-end-dark"
                } else {
                    "new-tab-end-light"
                },
                lead: None,
                act: Action::NewTab {
                    window,
                    tab: NewTab::default(),
                },
                frames: 12,
                width: 220,
                height: 400,
            },
        );
    }
}

pub(super) fn film_a_group_folding_right_after_a_new_tab() {
    let mut tabs: Vec<TabId> = Vec::new();
    let mut shot = Shot::open(|host, window| tabs = titled_tabs(host, window, 6));
    shot.act(Action::CreateGroup {
        tabs: vec![tabs[1].clone(), tabs[2].clone()],
        name: "Reading".into(),
    });
    shot.act(Action::ActivateTab {
        tab: tabs[4].clone(),
    });
    let group = shot
        .host
        .store()
        .snapshot()
        .group_of(tabs[1].as_str())
        .map(|g| g.id.clone())
        .expect("the group");
    let window = shot.window.clone();
    roll(
        &mut shot,
        Film {
            name: "fold-after-new-tab",
            lead: Some(Action::NewTab {
                window,
                tab: NewTab::default(),
            }),
            act: Action::UpdateGroup {
                group,
                patch: ardia_state::actions::GroupPatch {
                    collapsed: Some(true),
                    ..Default::default()
                },
            },
            frames: 14,
            width: 200,
            height: 460,
        },
    );
}

fn film_a_group_folding(name: &'static str, active: Option<usize>, unfold: bool) {
    let mut tabs: Vec<TabId> = Vec::new();
    let mut shot = Shot::open(|host, window| tabs = titled_tabs(host, window, 7));
    shot.act(Action::CreateGroup {
        tabs: vec![tabs[1].clone(), tabs[2].clone(), tabs[3].clone()],
        name: "Reading".into(),
    });
    shot.act(Action::ActivateTab {
        tab: tabs[active.map_or(5, |ix| ix + 1)].clone(),
    });
    let group = shot
        .host
        .store()
        .snapshot()
        .group_of(tabs[1].as_str())
        .map(|g| g.id.clone())
        .expect("the group");
    let fold = |collapsed| Action::UpdateGroup {
        group: group.clone(),
        patch: ardia_state::actions::GroupPatch {
            collapsed: Some(collapsed),
            ..Default::default()
        },
    };
    if unfold {
        shot.act(fold(true));
    }
    roll(
        &mut shot,
        Film {
            name,
            lead: None,
            act: fold(!unfold),
            frames: 12,
            width: 200,
            height: 400,
        },
    );
}

pub(super) fn film_folding_a_group_holding_the_active_tab() {
    film_a_group_folding("fold-holding-active", Some(0), false);
}

pub(super) fn film_unfolding_a_group_holding_the_active_tab() {
    film_a_group_folding("unfold-holding-active", Some(0), true);
}

pub(super) fn film_folding_a_group_with_the_active_tab_outside() {
    film_a_group_folding("fold-active-outside", None, false);
}

pub(super) fn film_a_space_switch_between_top_apps_and_none() {
    for appearance in ["dark", "light"] {
        let mut spaces = None;
        let mut shot = Shot::open(|host, window| {
            host.dispatch(Action::UpdateSettings {
                patch: SettingsPatch::new()
                    .set("addressBar", "sidebar")
                    .set("appearance", appearance),
                from_sync: false,
            });
            let open = |name: &str| -> TabId {
                host.store()
                    .dispatch(Action::NewTab {
                        window: window.clone(),
                        tab: NewTab {
                            url: Some(format!("https://{name}.example/")),
                            ..NewTab::default()
                        },
                    })
                    .expect("a new tab")
                    .tab
                    .expect("the tab")
            };
            let (home, top_row) = {
                let state = host.store().snapshot();
                let opened = state.window(window.as_str()).expect("the window");
                (
                    opened.profile_id.clone(),
                    opened
                        .active_tab()
                        .cloned()
                        .expect("the window's first tab"),
                )
            };
            for name in ["tasks", "search"] {
                host.dispatch(Action::SetPin {
                    tab: open(name),
                    pin: Some(ardia_state::model::TabPin::TILE),
                });
            }
            open("home-second");
            host.dispatch(Action::ActivateTab { tab: top_row });
            host.dispatch(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            });
            let work = host
                .store()
                .snapshot()
                .profile_order
                .iter()
                .find(|p| **p != home)
                .cloned()
                .expect("the work space");
            host.dispatch(Action::SwitchProfile {
                window: window.clone(),
                profile: work.clone(),
            });
            let work_top = host
                .store()
                .snapshot()
                .window(window.as_str())
                .and_then(|opened| opened.active_tab().cloned());
            let first = open("work-first");
            open("work-second");
            host.dispatch(Action::ActivateTab {
                tab: work_top.unwrap_or(first),
            });
            host.dispatch(Action::SwitchProfile {
                window: window.clone(),
                profile: home.clone(),
            });
            spaces = Some((home, work));
        });
        let (home, work) = spaces.expect("two spaces");
        let name = format!("space-switch-top-apps-{appearance}");
        for _ in 0..15 {
            ardia_ui::sidebar::motion_clock::advance(FRAME);
            shot.film_frame(&name, 0, 240, 240);
        }
        let mut n = 0;
        for profile in [work, home] {
            shot.host.dispatch(Action::SwitchProfile {
                window: shot.window.clone(),
                profile,
            });
            for _ in 0..30 {
                n += 1;
                shot.film_frame(&name, n, 240, 240);
                ardia_ui::sidebar::motion_clock::advance(FRAME);
            }
        }
    }
}

pub(super) fn film_nested_fold() {
    let mut tabs = Vec::new();
    let mut shot = Shot::open(|host, window| tabs = titled_tabs(host, window, 7));
    for (name, range) in [("Reading", 1..6), ("Research", 2..5)] {
        shot.act(Action::CreateGroup {
            tabs: tabs[range].to_vec(),
            name: name.into(),
        });
    }
    shot.act(Action::ActivateTab {
        tab: tabs[3].clone(),
    });
    let state = shot.host.store().snapshot();
    let group = state.group_of(tabs[1].as_str()).expect("outer folder");
    for (name, collapsed) in [("nested-fold", true), ("nested-unfold", false)] {
        roll(
            &mut shot,
            Film {
                name,
                lead: None,
                act: Action::UpdateGroup {
                    group: group.id.clone(),
                    patch: ardia_state::GroupPatch {
                        collapsed: Some(collapsed),
                        ..Default::default()
                    },
                },
                frames: 12,
                width: 250,
                height: 510,
            },
        );
    }
}
