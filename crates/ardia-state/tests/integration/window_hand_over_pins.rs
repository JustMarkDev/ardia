use crate::common::{World, check_invariants};
use ardia_state::actions::{Action, NewTab, Outcome};
use ardia_state::model::TabPin;
use ardia_state::settings::SettingsPatch;
use ardia_state::{ProfileId, TabId, WindowId};

fn counted(outcome: &Outcome, field: &str) -> u64 {
    outcome
        .counts
        .iter()
        .filter(|(name, _)| *name == field)
        .map(|(_, n)| n)
        .sum()
}

fn share(w: &mut World, on: bool) {
    w.act(Action::UpdateSettings {
        patch: SettingsPatch::new().set("shareTabsAcrossWindows", on),
        from_sync: false,
    });
}

fn profile(w: &mut World, name: &str) -> ProfileId {
    w.act(Action::CreateProfile {
        name: name.into(),
        color: None,
        icon: None,
    })
    .profile
    .expect("a profile")
}

fn tab_in(w: &mut World, window: &WindowId, profile: &ProfileId, url: &str) -> TabId {
    w.act(Action::NewTab {
        window: window.clone(),
        tab: NewTab {
            url: Some(url.into()),
            profile: Some(profile.clone()),
            background: true,
            ..NewTab::default()
        },
    })
    .tab
    .expect("a tab")
}

fn listed(w: &World, window: &WindowId, profile: &ProfileId) -> Vec<TabId> {
    w.state.windows[window]
        .tab_ids
        .iter()
        .filter(|id| w.state.tabs[*id].profile_id == *profile)
        .cloned()
        .collect()
}

fn two_windows(w: &mut World) -> (WindowId, WindowId) {
    let a = w.open();
    w.open_tab(&a, "https://a1.com/");
    let b = w.open();
    w.open_tab(&b, "https://b1.com/");
    share(w, true);
    (a, b)
}

#[test]
fn a_profile_handed_to_the_open_window_keeps_its_pinned_tabs_and_pinned_folders() {
    let mut w = World::new();
    let (a, b) = two_windows(&mut w);
    let work = profile(&mut w, "Work");
    let pin = tab_in(&mut w, &b, &work, "https://pin.com/");
    let in_folder = tab_in(&mut w, &b, &work, "https://folder.com/");
    let loose = tab_in(&mut w, &b, &work, "https://loose.com/");
    w.act(Action::PinTabs {
        tabs: vec![pin.clone()],
        pin: Some(TabPin::TILE),
    });
    w.act(Action::GroupTabs {
        tabs: vec![in_folder],
        name: "Folder".into(),
        pinned: true,
    });
    assert!(listed(&w, &a, &work).is_empty(), "only B shows Work");
    let closed = w.act(Action::CloseWindow { window: b.clone() });
    assert!(!w.state.windows.contains_key(&b), "B closed");
    assert!(
        listed(&w, &a, &work).contains(&loose),
        "Work's unpinned tab moved to A"
    );
    assert!(
        !w.state.persisted.parked_pins.contains_key(&work),
        "nothing waits in the park: A holds Work's pins"
    );
    let shown: Vec<_> = listed(&w, &a, &work)
        .iter()
        .map(|id| w.state.tabs[id].clone())
        .collect();
    let pinned = shown
        .iter()
        .find(|t| t.pin.is_some() && t.pin_key() == pin.as_str())
        .expect("Work's pinned tab is in A");
    assert_eq!(
        pinned.pinned_url.as_deref().unwrap_or(pinned.url.as_str()),
        "https://pin.com/"
    );
    let folders: Vec<_> = w
        .state
        .groups
        .values()
        .filter(|g| g.pinned && g.window_id == a && g.profile_id == work)
        .collect();
    assert_eq!(
        folders.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(),
        ["Folder"],
        "and its pinned folder"
    );
    assert_eq!(
        folders[0]
            .tab_ids
            .iter()
            .map(|id| w.state.tabs[id].url.as_str())
            .collect::<Vec<_>>(),
        ["https://folder.com/"]
    );
    assert_eq!(listed(&w, &a, &work).len(), 3);
    assert_eq!(
        counted(&closed, "window_close_pins_kept"),
        2,
        "counted: the pinned tab and the folder's tab"
    );
    assert_eq!(counted(&closed, "window_close_pin_ids_renewed"), 0);
    check_invariants(&w.state);
}

#[test]
fn a_profile_neither_handed_over_nor_shown_elsewhere_still_parks_its_pins() {
    let mut w = World::new();
    let (a, b) = two_windows(&mut w);
    let work = profile(&mut w, "Work");
    let pin = tab_in(&mut w, &b, &work, "https://pin.com/");
    w.act(Action::PinTabs {
        tabs: vec![pin.clone()],
        pin: Some(TabPin::TILE),
    });
    let closed = w.act(Action::CloseWindow { window: b.clone() });
    assert!(listed(&w, &a, &work).is_empty(), "A doesn't show Work");
    assert_eq!(
        w.state.persisted.parked_pins[&work]
            .tabs
            .iter()
            .map(|t| t.id.as_str())
            .collect::<Vec<_>>(),
        [pin.as_str()],
        "Work's pin is parked"
    );
    assert_eq!(counted(&closed, "window_close_pins_kept"), 0);
    check_invariants(&w.state);
}

#[test]
fn with_sharing_off_the_closing_window_parks_its_pins_and_hands_nothing_on() {
    let mut w = World::new();
    let (a, b) = two_windows(&mut w);
    share(&mut w, false);
    let work = profile(&mut w, "Work");
    let pin = tab_in(&mut w, &b, &work, "https://pin.com/");
    tab_in(&mut w, &b, &work, "https://loose.com/");
    w.act(Action::PinTabs {
        tabs: vec![pin],
        pin: Some(TabPin::TILE),
    });
    let closed = w.act(Action::CloseWindow { window: b.clone() });
    assert!(listed(&w, &a, &work).is_empty());
    assert!(w.state.persisted.parked_pins.contains_key(&work));
    assert_eq!(counted(&closed, "window_close_pins_kept"), 0);
    check_invariants(&w.state);
}
