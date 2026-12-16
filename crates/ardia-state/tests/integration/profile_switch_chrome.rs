use crate::common::{World, check_invariants};
use ardia_state::actions::Action;
use ardia_state::windows::Popover;
use ardia_state::{ProfileId, WindowId};

fn work_profile(w: &mut World) -> ProfileId {
    w.act(Action::CreateProfile {
        name: "Work".into(),
        color: None,
        icon: None,
    })
    .profile
    .expect("a profile")
}

fn switch(w: &mut World, window: &WindowId, profile: &ProfileId) {
    w.act(Action::SwitchProfile {
        window: window.clone(),
        profile: profile.clone(),
    });
}

#[test]
fn switching_profile_drops_the_old_profiles_selection_and_popover() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "https://a.test/");
    let b = w.open_tab(&win, "https://b.test/");
    let work = work_profile(&mut w);
    w.act(Action::SelectTabs {
        window: win.clone(),
        tabs: vec![a.clone(), b.clone()],
    });
    w.act(Action::SetPopover {
        window: win.clone(),
        popover: Some(Popover::SiteControls),
    });
    switch(&mut w, &win, &work);
    let chrome = &w.state.windows[&win].chrome;
    assert!(
        chrome.selection.is_empty(),
        "⌘W after a switch must not close the other profile's selected tabs"
    );
    assert_eq!(chrome.selection_anchor, None);
    assert_eq!(chrome.popover, None);
    let shown = w.active(&win);
    w.close(&[&shown]);
    assert!(w.state.tabs.contains_key(&a) && w.state.tabs.contains_key(&b));
    check_invariants(&w.state);
}

#[test]
fn switching_profile_hides_and_ends_the_old_profiles_peek() {
    let mut w = World::new();
    let win = w.open();
    let home = w.default_profile();
    w.open_tab(&win, "https://a.test/");
    let work = work_profile(&mut w);
    let peek = w
        .act(Action::OpenPeek {
            window: win.clone(),
            url: "https://peek.test/".into(),
            source: None,
        })
        .tab
        .expect("a peek");
    assert!(w.state.shown_peek(win.as_str()).is_some());
    switch(&mut w, &win, &work);
    assert!(
        w.state.shown_peek(win.as_str()).is_none(),
        "the old profile's peek is hidden after a switch"
    );
    assert!(
        w.state.windows[&win].chrome.peek.is_none(),
        "the old profile's peek ends with the switch"
    );
    assert!(!w.state.tabs.contains_key(&peek));
    switch(&mut w, &win, &home);
    assert!(w.state.shown_peek(win.as_str()).is_none());
    check_invariants(&w.state);
}

#[test]
fn a_peek_from_another_profile_is_never_shown() {
    let mut w = World::new();
    let win = w.open();
    w.open_tab(&win, "https://a.test/");
    let work = work_profile(&mut w);
    let peek = w
        .act(Action::OpenPeek {
            window: win.clone(),
            url: "https://peek.test/".into(),
            source: None,
        })
        .tab
        .expect("a peek");
    let mut state = w.state.clone();
    {
        let windows = std::sync::Arc::make_mut(&mut state.windows);
        let window = std::sync::Arc::make_mut(windows.get_mut(&win).expect("window"));
        window.chrome.peek.as_mut().expect("peek").source_tab_id = None;
        window.profile_id = work;
    }
    assert!(state.tabs.contains_key(&peek));
    assert!(
        state.shown_peek(win.as_str()).is_none(),
        "a peek whose tab belongs to another profile than the window's isn't shown"
    );
}

#[test]
fn switching_into_a_profile_whose_pins_are_parked_shows_a_new_tab_not_the_first_pin() {
    let mut w = World::new();
    let first = w.open();
    let work = work_profile(&mut w);
    switch(&mut w, &first, &work);
    let mail = w.open_tab(&first, "https://mail.test/");
    w.act(Action::SetPin {
        tab: mail,
        pin: Some(ardia_state::model::TabPin::TILE),
    });
    let notes = w.open_tab(&first, "https://notes.test/");
    w.act(Action::SetPin {
        tab: notes,
        pin: Some(ardia_state::model::TabPin::Row),
    });
    let second = w
        .act(Action::OpenWindow {
            kind: ardia_state::windows::WindowKind::Main,
            profile: Some(w.default_profile()),
            url: None,
            frame: None,
        })
        .window
        .expect("a window");
    w.act(Action::CloseWindow {
        window: first.clone(),
    });
    assert_eq!(
        w.state.persisted.parked_pins[&work].tabs.len(),
        2,
        "the work pins are parked"
    );
    switch(&mut w, &second, &work);
    let shown = &w.state.tabs[&w.active(&second)];
    assert_eq!(shown.profile_id, work);
    assert!(
        !shown.is_pinned(),
        "the switch shows a new tab, as the old app does, not the first parked pin"
    );
    assert!(shown.url.is_empty());
    let pins: Vec<_> = w
        .state
        .view_tabs(second.as_str(), Some(&work))
        .iter()
        .filter(|t| t.is_pinned())
        .map(|t| t.url.clone())
        .collect();
    assert_eq!(pins, ["https://mail.test/", "https://notes.test/"]);
    check_invariants(&w.state);
}

#[test]
fn switching_back_shows_the_remembered_tab_even_when_it_sleeps() {
    let mut w = World::new();
    let win = w.open();
    let home = w.default_profile();
    let work = work_profile(&mut w);
    switch(&mut w, &win, &work);
    w.open_tab(&win, "https://a.test/");
    let b = w.open_tab(&win, "https://b.test/");
    w.open_tab(&win, "https://c.test/");
    w.act(Action::ActivateTab { tab: b.clone() });
    switch(&mut w, &win, &home);
    w.act(Action::SleepTabs {
        tabs: vec![b.clone()],
    });
    switch(&mut w, &win, &work);
    assert_eq!(w.active(&win), b);
    check_invariants(&w.state);
}

#[test]
fn with_no_remembered_tab_the_switch_shows_the_first_awake_tab() {
    let mut w = World::new();
    let win = w.open();
    let home = w.default_profile();
    let work = work_profile(&mut w);
    switch(&mut w, &win, &work);
    let blank = w.active(&win);
    let a = w.open_tab(&win, "https://a.test/");
    let b = w.open_tab(&win, "https://b.test/");
    w.close(&[&blank]);
    switch(&mut w, &win, &home);
    w.act(Action::SleepTabs {
        tabs: vec![a.clone()],
    });
    assert!(w.state.tabs[&a].page.is_asleep());
    assert!(!w.state.tabs[&b].page.is_asleep());
    assert_eq!(
        w.state.view_tabs(win.as_str(), Some(&work))[0].id,
        a,
        "the asleep tab comes first"
    );
    let mut state = w.state.clone();
    {
        let windows = std::sync::Arc::make_mut(&mut state.windows);
        let window = std::sync::Arc::make_mut(windows.get_mut(&win).expect("window"));
        window.active_tab_ids.shift_remove(&work);
    }
    w.state = state;
    switch(&mut w, &win, &work);
    assert_eq!(
        w.active(&win),
        b,
        "an asleep tab is passed over for the first awake one"
    );
    check_invariants(&w.state);
}

#[test]
fn activating_another_profiles_tab_drops_the_old_profiles_selection_popover_and_peek() {
    let mut w = World::new();
    let win = w.open();
    let home = w.default_profile();
    let work = work_profile(&mut w);
    switch(&mut w, &win, &work);
    let other = w.open_tab(&win, "https://work.test/");
    switch(&mut w, &win, &home);
    let a = w.open_tab(&win, "https://a.test/");
    let b = w.open_tab(&win, "https://b.test/");
    w.act(Action::SelectTabs {
        window: win.clone(),
        tabs: vec![a, b],
    });
    w.act(Action::SetPopover {
        window: win.clone(),
        popover: Some(Popover::SiteControls),
    });
    let peek = w
        .act(Action::OpenPeek {
            window: win.clone(),
            url: "https://peek.test/".into(),
            source: None,
        })
        .tab
        .expect("a peek");
    w.act(Action::ActivateTab { tab: other });
    assert_eq!(w.state.windows[&win].profile_id, work);
    let chrome = &w.state.windows[&win].chrome;
    assert!(
        chrome.selection.is_empty(),
        "the old profile's selection doesn't follow into the other profile"
    );
    assert_eq!(chrome.selection_anchor, None);
    assert_eq!(chrome.popover, None);
    assert!(chrome.peek.is_none(), "the old profile's peek ends");
    assert!(!w.state.tabs.contains_key(&peek));
    check_invariants(&w.state);
}
