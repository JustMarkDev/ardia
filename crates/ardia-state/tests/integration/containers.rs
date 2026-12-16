use crate::common::{World, check_invariants};
use ardia_state::actions::{Action, ActionError};
use ardia_state::profiles::ColorChoice;
use ardia_state::{ContainerId, ProfileId};

fn first_container(w: &World, profile: &ProfileId, name: &str) -> ContainerId {
    w.state.profiles[profile]
        .containers
        .iter()
        .find(|c| c.name == name)
        .expect("a default container")
        .id
        .clone()
}

fn create_work_profile(w: &mut World) -> ProfileId {
    w.act(Action::CreateProfile {
        name: "Side".into(),
        color: None,
        icon: None,
    })
    .profile
    .expect("a profile")
}

#[test]
fn the_default_profile_and_a_created_profile_both_start_with_four_containers() {
    let mut w = World::new();
    let home = w.default_profile();
    let side = create_work_profile(&mut w);
    for profile in [&home, &side] {
        let names: Vec<&str> = w.state.profiles[profile]
            .containers
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        assert_eq!(names, ["Personal", "Work", "Banking", "Shopping"]);
    }
}

#[test]
fn creating_a_container_adds_it_with_a_trimmed_name() {
    let mut w = World::new();
    let home = w.default_profile();
    w.act(Action::CreateContainer {
        profile: home.clone(),
        name: "  Travel  ".into(),
        color: ColorChoice::default(),
        icon: Some("airplane".into()),
    });
    let containers = &w.state.profiles[&home].containers;
    assert_eq!(containers.len(), 5);
    let travel = containers.last().unwrap();
    assert_eq!(travel.name, "Travel");
    assert_eq!(travel.icon.as_deref(), Some("airplane"));
}

#[test]
fn updating_a_container_changes_its_name_color_and_icon() {
    let mut w = World::new();
    let home = w.default_profile();
    let work = first_container(&w, &home, "Work");
    w.act(Action::UpdateContainer {
        profile: home.clone(),
        container: work.clone(),
        name: "Office".into(),
        color: ColorChoice::default(),
        icon: None,
    });
    let updated = w.state.profiles[&home].container(&work).unwrap();
    assert_eq!(updated.name, "Office");
    assert_eq!(updated.color, ColorChoice::default());
    assert_eq!(updated.icon, None);
}

#[test]
fn deleting_a_container_leaves_its_tabs_open_on_the_default_data() {
    let mut w = World::new();
    let window = w.open();
    let home = w.default_profile();
    let work = first_container(&w, &home, "Work");
    let tab = w.open_tab(&window, "https://a.example");
    w.act(Action::MoveTabToContainer {
        tab: tab.clone(),
        container: Some(work.clone()),
    });
    assert_eq!(w.state.tabs[&tab].container_id, Some(work.clone()));
    w.act(Action::DeleteContainer {
        profile: home.clone(),
        container: work.clone(),
    });
    assert_eq!(w.state.tabs[&tab].container_id, None);
    assert!(w.state.profiles[&home].container(&work).is_none());
    assert!(w.state.profiles.contains_key(&home));
    check_invariants(&w.state);
}

#[test]
fn a_closed_tab_reopens_outside_a_container_deleted_while_it_was_closed() {
    let mut w = World::new();
    let window = w.open();
    let home = w.default_profile();
    let work = first_container(&w, &home, "Work");
    let tab = w.open_tab(&window, "https://a.example");
    w.open_tab(&window, "https://b.example");
    w.act(Action::MoveTabToContainer {
        tab: tab.clone(),
        container: Some(work.clone()),
    });
    w.act(Action::CloseTabs {
        tabs: vec![tab],
        last_closes_window: false,
    });
    w.act(Action::DeleteContainer {
        profile: home,
        container: work,
    });
    let reopened = w
        .act(Action::ReopenClosed {
            window: Some(window),
        })
        .tab
        .expect("the closed tab reopens");
    assert_eq!(w.state.tabs[&reopened].container_id, None);
    assert!(w.state.closed.snapshots().all(|s| s.container_id.is_none()));
    check_invariants(&w.state);
}

#[test]
fn open_in_container_creates_a_tab_in_that_container() {
    let mut w = World::new();
    let window = w.open();
    let home = w.default_profile();
    let banking = first_container(&w, &home, "Banking");
    let before = w.order(&window).len();
    w.act(Action::OpenInContainer {
        profile: home,
        container: Some(banking.clone()),
        window: None,
        url: None,
        new_window: false,
    });
    let tabs = w
        .state
        .tabs
        .values()
        .filter(|t| t.container_id.as_ref() == Some(&banking))
        .count();
    assert_eq!(tabs, 1);
    assert_eq!(w.order(&window).len(), before + 1);
}

#[test]
fn a_link_opened_from_a_container_tab_inherits_the_container() {
    let mut w = World::new();
    let window = w.open();
    let home = w.default_profile();
    let shopping = first_container(&w, &home, "Shopping");
    let opener = w.open_tab(&window, "https://a.example");
    w.act(Action::MoveTabToContainer {
        tab: opener.clone(),
        container: Some(shopping.clone()),
    });
    let child = w.open_child(&window, &opener, "https://b.example", false);
    assert_eq!(w.state.tabs[&child].container_id, Some(shopping));
}

#[test]
fn a_tab_opened_from_an_opener_in_another_profile_gets_no_container() {
    let mut w = World::new();
    let window = w.open();
    let home = w.default_profile();
    let work = first_container(&w, &home, "Work");
    let opener = w.open_tab(&window, "https://a.example");
    w.act(Action::MoveTabToContainer {
        tab: opener.clone(),
        container: Some(work),
    });
    let side = create_work_profile(&mut w);
    w.act(Action::SwitchProfile {
        window: window.clone(),
        profile: side.clone(),
    });
    w.act(Action::NewTab {
        window: window.clone(),
        tab: ardia_state::NewTab {
            url: Some("https://b.example".into()),
            opener: Some(opener),
            require_profile: Some(side.clone()),
            ..ardia_state::NewTab::default()
        },
    });
    let crossed: Vec<_> = w
        .state
        .tabs
        .values()
        .filter(|t| t.profile_id == side && t.url == "https://b.example")
        .collect();
    assert!(crossed.iter().all(|t| t.container_id.is_none()));
}

#[test]
fn empty_and_whitespace_only_container_names_are_rejected() {
    let mut w = World::new();
    let home = w.default_profile();
    let work = first_container(&w, &home, "Work");
    for name in ["", "   \t"] {
        let created = w.try_act(Action::CreateContainer {
            profile: home.clone(),
            name: name.into(),
            color: ColorChoice::default(),
            icon: None,
        });
        assert!(matches!(created, Err(ActionError::Invalid(_))));
        let updated = w.try_act(Action::UpdateContainer {
            profile: home.clone(),
            container: work.clone(),
            name: name.into(),
            color: ColorChoice::default(),
            icon: None,
        });
        assert!(matches!(updated, Err(ActionError::Invalid(_))));
    }
    assert_eq!(w.state.profiles[&home].containers.len(), 4);
    assert_eq!(
        w.state.profiles[&home].container(&work).unwrap().name,
        "Work"
    );
}

#[test]
fn unknown_containers_are_rejected_without_changing_anything() {
    let mut w = World::new();
    let window = w.open();
    let home = w.default_profile();
    let tab = w.open_tab(&window, "https://a.example");
    let ghost = ContainerId::new("ghost");
    let attempts = [
        Action::UpdateContainer {
            profile: home.clone(),
            container: ghost.clone(),
            name: "X".into(),
            color: ColorChoice::default(),
            icon: None,
        },
        Action::DeleteContainer {
            profile: home.clone(),
            container: ghost.clone(),
        },
        Action::OpenInContainer {
            profile: home.clone(),
            container: Some(ghost.clone()),
            window: None,
            url: None,
            new_window: false,
        },
        Action::MoveTabToContainer {
            tab: tab.clone(),
            container: Some(ghost),
        },
    ];
    let tabs_before = w.state.tabs.len();
    for attempt in attempts {
        assert!(matches!(
            w.try_act(attempt),
            Err(ActionError::NoContainer(_))
        ));
    }
    assert_eq!(w.state.tabs.len(), tabs_before);
    assert_eq!(w.state.tabs[&tab].container_id, None);
    assert_eq!(w.state.profiles[&home].containers.len(), 4);
}

#[test]
fn a_container_from_another_profile_cannot_be_applied_to_a_tab() {
    let mut w = World::new();
    let window = w.open();
    let home = w.default_profile();
    let side = create_work_profile(&mut w);
    let foreign = first_container(&w, &side, "Work");
    let tab = w.open_tab(&window, "https://a.example");
    assert_eq!(w.state.tabs[&tab].profile_id, home);
    let result = w.try_act(Action::MoveTabToContainer {
        tab,
        container: Some(foreign),
    });
    assert!(matches!(result, Err(ActionError::NoContainer(_))));
}

#[test]
fn a_container_tab_stays_on_chromium_even_when_webkit_is_the_only_engine() {
    use ardia_state::engines::tab_engine;
    use ardia_state::model::PageEngine;
    let mut w = World::new();
    let window = w.open();
    let home = w.default_profile();
    let work = first_container(&w, &home, "Work");
    w.act(Action::UpdateSettings {
        patch: ardia_state::settings::SettingsPatch::new().set("engineMode", "webkit"),
        from_sync: false,
    });
    let tab = w.open_tab(&window, "https://mail.example/");
    assert_eq!(tab_engine(&w.state, tab.as_str()), PageEngine::Webkit);
    w.act(Action::MoveTabToContainer {
        tab: tab.clone(),
        container: Some(work),
    });
    assert_eq!(tab_engine(&w.state, tab.as_str()), PageEngine::Chromium);
}

#[test]
fn a_pinned_container_tab_is_mirrored_into_another_window_with_its_container() {
    use ardia_state::model::TabPin;
    let mut w = World::new();
    let first = w.open();
    let home = w.default_profile();
    let banking = first_container(&w, &home, "Banking");
    let work = first_container(&w, &home, "Work");
    let tab = w.open_tab(&first, "https://bank.example/");
    w.act(Action::MoveTabToContainer {
        tab: tab.clone(),
        container: Some(banking.clone()),
    });
    w.act(Action::SetPin {
        tab: tab.clone(),
        pin: Some(TabPin::TILE),
    });
    let second = w.open();
    let copy = |w: &World| {
        w.state
            .view_tabs(second.as_str(), None)
            .into_iter()
            .find(|t| t.pin.is_some() && t.url.starts_with("https://bank.example"))
            .map(|t| t.id.clone())
            .expect("the pin is mirrored")
    };
    assert_eq!(w.state.tabs[&copy(&w)].container_id, Some(banking));
    w.act(Action::MoveTabToContainer {
        tab,
        container: Some(work.clone()),
    });
    assert_eq!(w.state.tabs[&copy(&w)].container_id, Some(work));
    check_invariants(&w.state);
}

#[test]
fn a_tab_holding_a_container_its_profile_lacks_loses_it_on_its_next_change() {
    let mut w = World::new();
    let window = w.open();
    let side = create_work_profile(&mut w);
    let foreign = first_container(&w, &side, "Work");
    let tab = w.open_tab(&window, "https://planted.example/");
    let tabs = std::sync::Arc::make_mut(&mut w.state.tabs);
    std::sync::Arc::make_mut(tabs.get_mut(&tab).unwrap()).container_id = Some(foreign);
    w.act(Action::Navigate {
        tab: tab.clone(),
        input: "https://planted.example/next".into(),
    });
    assert_eq!(w.state.tabs[&tab].container_id, None);
    check_invariants(&w.state);
}

#[test]
fn a_container_tab_offers_no_switch_to_webkit() {
    use ardia_state::engines::{mode_engine_for, tab_menu_engine_item, toggle_title};
    use ardia_state::model::PageEngine;
    let mut w = World::new();
    let window = w.open();
    let home = w.default_profile();
    let work = first_container(&w, &home, "Work");
    let tab = w.open_tab(&window, "https://mail.example/");
    assert!(tab_menu_engine_item(&w.state, &w.state.tabs[&tab]).is_some());
    w.act(Action::MoveTabToContainer {
        tab: tab.clone(),
        container: Some(work),
    });
    let listed = w.state.tabs[&tab].clone();
    assert_eq!(tab_menu_engine_item(&w.state, &listed), None);
    assert!(!toggle_title(&w.state, Some(tab.as_str())).1);
    assert_eq!(
        mode_engine_for(&w.state, &listed, "https://mail.example/"),
        Some(PageEngine::Chromium)
    );
}
