use crate::common;
use crate::common::{World, check_invariants, data_dir_with, reloaded};
use ardia_state::actions::Action;
use ardia_state::ids::{TabId, WindowId};
use ardia_state::model::{PageKind, TabPin};
use ardia_state::persistence::session::{LoadOptions, SESSION, SessionSource};
use ardia_state::settings::{OnLaunch, SettingsPatch};
use ardia_state::splits::SplitSide;
use ardia_state::state::BrowserState;
use ardia_state::store::load_state;
use serde_json::json;

fn set(world: &mut World, key: &str, value: impl serde::Serialize) {
    world.act(Action::UpdateSettings {
        patch: SettingsPatch::new().set(key, value),
        from_sync: false,
    });
}

fn keep_unloaded(world: &mut World) {
    set(world, "restoreSession", true);
    set(world, "restoreTabsUnloaded", true);
}

fn restart(world: &World) -> World {
    let state = reloaded(&world.state, world.now + 60_000);
    check_invariants(&state);
    let mut next = World::from_state(state);
    next.now = world.now + 60_000;
    next
}

fn empty_cards(world: &World, window: &WindowId) -> Vec<TabId> {
    world.state.windows[window]
        .tab_ids
        .iter()
        .filter(|id| world.state.is_empty_card_tab(&world.state.tabs[*id]))
        .cloned()
        .collect()
}

fn unloaded(world: &World, tab: &TabId) -> bool {
    let listed = &world.state.tabs[tab];
    listed.page.kind == PageKind::Idle
        && !listed.page.has_page()
        && ardia_state::pin_share::is_page_unloaded(&world.state, tab)
}

fn only_window(world: &World) -> WindowId {
    assert_eq!(world.state.window_order.len(), 1);
    world.state.window_order[0].clone()
}

fn browsing() -> (World, WindowId, [TabId; 4]) {
    let mut world = World::new();
    let window = world.open();
    let opened_with = empty_cards(&world, &window);
    let pinned = world.open_tab(&window, "https://pinned.test/");
    world.act(Action::PinTabs {
        tabs: vec![pinned.clone()],
        pin: Some(TabPin::Row),
    });
    let a = world.open_tab(&window, "https://a.test/");
    let b = world.open_tab(&window, "https://b.test/");
    let c = world.open_tab(&window, "https://c.test/");
    for card in &opened_with {
        world.close(&[card]);
    }
    world.act(Action::ActivateTab { tab: b.clone() });
    assert!(empty_cards(&world, &window).is_empty());
    (world, window, [pinned, a, b, c])
}

#[test]
fn keep_tabs_unloaded_keeps_every_tab_unloaded_and_opens_to_one_empty_tab() {
    let (mut world, window, tabs) = browsing();
    keep_unloaded(&mut world);
    let launched = restart(&world);
    assert_eq!(
        launched.state.settings.on_launch(),
        OnLaunch::KeepTabsUnloaded
    );
    assert_eq!(only_window(&launched), window);
    for tab in &tabs {
        assert!(launched.state.tabs.contains_key(tab), "{tab} stays listed");
        assert!(unloaded(&launched, tab), "{tab} waits for a click");
    }
    assert!(launched.state.tabs[&tabs[0]].is_pinned());
    let cards = empty_cards(&launched, &window);
    assert_eq!(cards.len(), 1);
    assert_eq!(launched.active(&window), cards[0]);
    assert!(
        tabs.iter()
            .all(|t| !launched.state.tab_is_active_or_peek(window.as_str(), t)),
        "no restored page is shown"
    );
}

#[test]
fn restarting_again_reuses_the_empty_tab_instead_of_adding_another() {
    let (mut world, window, tabs) = browsing();
    keep_unloaded(&mut world);
    let first = restart(&world);
    let card = first.active(&window);
    let second = restart(&first);
    assert_eq!(empty_cards(&second, &window), std::slice::from_ref(&card));
    assert_eq!(second.active(&window), card);

    let mut browsed = second;
    browsed.act(Action::ActivateTab {
        tab: tabs[3].clone(),
    });
    let third = restart(&browsed);
    assert_eq!(empty_cards(&third, &window), std::slice::from_ref(&card));
    assert_eq!(third.active(&window), card);
    assert!(unloaded(&third, &tabs[3]));
}

#[test]
fn cycling_from_the_empty_tab_shows_only_the_tab_it_lands_on() {
    let (mut world, window, tabs) = browsing();
    keep_unloaded(&mut world);
    let mut launched = restart(&world);
    let card = launched.active(&window);
    launched.act(Action::CycleTab {
        window: window.clone(),
        delta: 1,
    });
    let landed = launched.active(&window);
    assert_ne!(landed, card);
    assert!(tabs.contains(&landed));
    assert!(
        tabs.iter()
            .filter(|t| **t != landed)
            .all(|t| unloaded(&launched, t))
    );
}

#[test]
fn closing_the_empty_tab_goes_back_to_where_you_left_off() {
    let (mut world, window, tabs) = browsing();
    keep_unloaded(&mut world);
    for new_tab_opens in ["page", "commandBar"] {
        let mut world = restart(&world);
        set(&mut world, "newTabOpens", new_tab_opens);
        let card = world.active(&window);
        let leaves_empty = world.state.leaves_empty_window(&card);
        world.act(Action::CloseTabs {
            tabs: vec![card],
            last_closes_window: !leaves_empty,
        });
        assert_eq!(
            world.state.window_order.as_slice(),
            std::slice::from_ref(&window),
            "closing the empty tab keeps the window and its tabs ({new_tab_opens})"
        );
        assert_eq!(world.active(&window), tabs[2], "{new_tab_opens}");
        assert!(
            tabs.iter()
                .filter(|t| **t != tabs[2])
                .all(|t| unloaded(&world, t))
        );
        assert!(empty_cards(&world, &window).is_empty());
        check_invariants(&world.state);
    }
}

#[test]
fn the_empty_tab_follows_new_tab_opens_the_command_bar() {
    let (mut world, window, _) = browsing();
    keep_unloaded(&mut world);
    set(&mut world, "newTabOpens", "commandBar");
    let launched = restart(&world);
    let card = launched.active(&window);
    let listed = &launched.state.tabs[&card];
    assert!(launched.state.hidden_empty_card(listed));
    assert_eq!(empty_cards(&launched, &window), std::slice::from_ref(&card));
    let again = restart(&launched);
    assert_eq!(empty_cards(&again, &window), [card]);
}

#[test]
fn a_split_that_was_showing_stays_unloaded_behind_the_empty_tab() {
    let (mut world, window, tabs) = browsing();
    let pane = world
        .act(Action::OpenSplitPane {
            window: window.clone(),
            side: SplitSide::Right,
            url: Some("https://pane.test/".into()),
        })
        .tab
        .expect("a pane");
    keep_unloaded(&mut world);
    let launched = restart(&world);
    let card = launched.active(&window);
    assert!(launched.state.split_of(card.as_str()).is_none());
    assert!(launched.state.split_of(pane.as_str()).is_some());
    assert!(unloaded(&launched, &pane));
    assert!(unloaded(&launched, &tabs[2]));
}

#[test]
fn every_window_opens_to_its_own_empty_tab() {
    let (mut world, first, _) = browsing();
    let second = world.open();
    let other = world.open_tab(&second, "https://other.test/");
    world.act(Action::ActivateTab { tab: other.clone() });
    keep_unloaded(&mut world);
    let launched = restart(&world);
    for window in [&first, &second] {
        let cards = empty_cards(&launched, window);
        assert_eq!(cards.len(), 1, "one empty tab in {window}");
        assert_eq!(launched.active(window), cards[0]);
    }
    assert!(unloaded(&launched, &other));
}

#[test]
fn keep_windows_and_tabs_still_shows_the_last_tab() {
    let (world, window, tabs) = browsing();
    assert_eq!(
        world.state.settings.on_launch(),
        OnLaunch::KeepWindowsAndTabs
    );
    let launched = restart(&world);
    assert_eq!(launched.active(&window), tabs[2]);
    assert!(empty_cards(&launched, &window).is_empty());
}

#[test]
fn start_fresh_wins_over_keep_tabs_unloaded() {
    let (mut world, _, tabs) = browsing();
    set(&mut world, "restoreTabsUnloaded", true);
    set(&mut world, "restoreSession", false);
    let launched = restart(&world);
    assert_eq!(launched.state.settings.on_launch(), OnLaunch::StartFresh);
    assert!(
        tabs[1..]
            .iter()
            .all(|t| !launched.state.tabs.contains_key(t))
    );
}

fn launched_from(settings: serde_json::Value, options: LoadOptions) -> BrowserState {
    let (world, _, _) = browsing();
    let mut doc = world.state.to_session_value();
    doc["settings"] = settings;
    let text = serde_json::to_vec(&doc).expect("a session document");
    let (_dir, data) = data_dir_with(&[(SESSION, &text)]);
    let (state, report, _) = load_state(&data, options, world.now + 60_000);
    assert_eq!(report.source, SessionSource::Primary);
    state
}

#[test]
fn older_restore_session_values_keep_their_meaning() {
    let none = LoadOptions::default();
    for (settings, expected) in [
        (json!({}), OnLaunch::KeepWindowsAndTabs),
        (
            json!({"restoreSession": true}),
            OnLaunch::KeepWindowsAndTabs,
        ),
        (json!({"restoreSession": false}), OnLaunch::StartFresh),
        (
            json!({"restoreSession": true, "restoreTabsUnloaded": true}),
            OnLaunch::KeepTabsUnloaded,
        ),
        (
            json!({"restoreSession": true, "restoreTabsUnloaded": "yes"}),
            OnLaunch::KeepWindowsAndTabs,
        ),
        (
            json!({"restoreTabsUnloaded": true}),
            OnLaunch::KeepTabsUnloaded,
        ),
    ] {
        let state = launched_from(settings.clone(), none);
        assert_eq!(state.settings.on_launch(), expected, "{settings}");
    }
}

#[test]
fn the_config_file_choice_overrides_the_saved_one_at_launch() {
    let from_file = LoadOptions {
        restore_session: Some(true),
        restore_tabs_unloaded: Some(true),
        ..LoadOptions::default()
    };
    let state = launched_from(json!({"restoreSession": false}), from_file);
    assert_eq!(state.settings.on_launch(), OnLaunch::KeepTabsUnloaded);
    let back = LoadOptions {
        restore_tabs_unloaded: Some(false),
        ..LoadOptions::default()
    };
    let state = launched_from(
        json!({"restoreSession": true, "restoreTabsUnloaded": true}),
        back,
    );
    assert_eq!(state.settings.on_launch(), OnLaunch::KeepWindowsAndTabs);
}

#[test]
fn the_config_file_choice_holds_without_a_saved_session_too() {
    let (_dir, data) = data_dir_with(&[]);
    let from_file = LoadOptions {
        restore_session: Some(true),
        restore_tabs_unloaded: Some(true),
        ..LoadOptions::default()
    };
    let (state, report, _) = load_state(&data, from_file, common::T0);
    assert_eq!(report.source, SessionSource::Fresh);
    assert_eq!(state.settings.on_launch(), OnLaunch::KeepTabsUnloaded);
    let (state, _, _) = load_state(&data, LoadOptions::default(), common::T0);
    assert_eq!(state.settings.on_launch(), OnLaunch::KeepWindowsAndTabs);
}

#[test]
fn an_empty_tab_folded_in_a_group_is_left_there_and_a_fresh_one_shows() {
    let (mut world, window, tabs) = browsing();
    let grouped = world.open_tab(&window, "");
    let group = world
        .act(Action::CreateGroup {
            tabs: vec![tabs[1].clone(), grouped.clone()],
            name: "Later".into(),
        })
        .group
        .expect("a group");
    world.act(Action::ActivateTab {
        tab: tabs[2].clone(),
    });
    keep_unloaded(&mut world);
    let launched = restart(&world);
    let shown = launched.active(&window);
    assert_ne!(shown, grouped);
    assert!(
        launched
            .state
            .is_empty_card_tab(&launched.state.tabs[&shown])
    );
    assert!(launched.state.group_of(shown.as_str()).is_none());
    assert!(launched.state.groups[&group].tab_ids.contains(&grouped));
    let again = restart(&launched);
    assert_eq!(again.active(&window), shown);
}
