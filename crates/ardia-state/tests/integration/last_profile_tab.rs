use crate::common::{World, check_invariants};
use ardia_state::actions::{Action, NewTab, PageUpdate};
use ardia_state::ids::{ProfileId, TabId, WindowId};
use ardia_state::model::TabPin;
use ardia_state::windows::WindowKind;

fn profile(w: &mut World, name: &str) -> ProfileId {
    w.act(Action::CreateProfile {
        name: name.into(),
        color: None,
        icon: None,
    })
    .profile
    .expect("a profile")
}

fn switch(w: &mut World, window: &WindowId, to: &ProfileId) {
    w.act(Action::SwitchProfile {
        window: window.clone(),
        profile: to.clone(),
    });
}

fn shown_tabs(w: &World, window: &WindowId) -> Vec<TabId> {
    w.state
        .view_tabs(window.as_str(), None)
        .iter()
        .map(|t| t.id.clone())
        .collect()
}

fn close_last(w: &mut World, tabs: Vec<TabId>) {
    w.act(Action::CloseTabs {
        tabs,
        last_closes_window: true,
    });
}

#[test]
fn closing_a_profiles_last_tab_keeps_the_window_and_the_other_profiles_tabs() {
    let mut w = World::new();
    let win = w.open();
    let personal = w.default_profile();
    let kept: Vec<TabId> = ["https://a.test/", "https://b.test/", "https://c.test/"]
        .iter()
        .map(|url| w.open_tab(&win, url))
        .collect();
    let personal_active = w.active(&win);
    let work = profile(&mut w, "Work");
    switch(&mut w, &win, &work);
    w.open_tab(&win, "https://video.test/");
    let work_tabs = shown_tabs(&w, &win);
    assert!(!work_tabs.is_empty());

    close_last(&mut w, work_tabs.clone());

    assert!(
        w.state.windows.contains_key(&win),
        "the window stays open while another profile still has tabs in it"
    );
    assert_eq!(w.state.windows[&win].profile_id, personal);
    assert_eq!(w.active(&win), personal_active);
    for tab in &kept {
        assert!(
            w.state.tabs.contains_key(tab),
            "{tab} belongs to another profile and stays open"
        );
    }
    assert!(w.state.closed.windows.is_empty());
    for tab in &work_tabs {
        assert!(!w.state.tabs.contains_key(tab));
    }
    assert!(
        w.state
            .closed
            .tabs
            .iter()
            .any(|c| c.tab.url == "https://video.test/"),
        "the closed tab can be reopened"
    );
    check_invariants(&w.state);
}

#[test]
fn the_window_shows_the_profile_used_last_among_those_left() {
    let mut w = World::new();
    let win = w.open();
    w.open_tab(&win, "https://personal.test/");
    let school = profile(&mut w, "School");
    let work = profile(&mut w, "Work");
    switch(&mut w, &win, &school);
    let school_tab = w.open_tab(&win, "https://school.test/");
    switch(&mut w, &win, &work);
    w.open_tab(&win, "https://work.test/");
    let work_tabs = shown_tabs(&w, &win);

    close_last(&mut w, work_tabs);

    assert_eq!(w.state.windows[&win].profile_id, school);
    assert_eq!(w.active(&win), school_tab);
    check_invariants(&w.state);
}

#[test]
fn a_window_with_only_one_profile_still_closes_with_its_last_tab() {
    let mut w = World::new();
    let win = w.open();
    let other = w.open();
    w.open_tab(&other, "https://keep.test/");
    let only = shown_tabs(&w, &win);
    close_last(&mut w, only);
    assert!(!w.state.windows.contains_key(&win));
    assert!(
        w.state
            .windows
            .values()
            .any(|x| x.id == other && x.kind == WindowKind::Main)
    );
}

#[test]
fn reopen_closed_tab_undoes_the_close_that_switched_the_profile() {
    let mut w = World::new();
    let win = w.open();
    let personal = w.default_profile();
    let older = w.open_tab(&win, "https://older-personal.test/");
    w.open_tab(&win, "https://personal.test/");
    w.close(&[&older]);
    let work = profile(&mut w, "Work");
    switch(&mut w, &win, &work);
    w.open_tab(&win, "https://video.test/");
    let work_tabs = shown_tabs(&w, &win);
    close_last(&mut w, work_tabs);
    assert_eq!(w.state.windows[&win].profile_id, personal);

    w.act(Action::ReopenClosed {
        window: Some(win.clone()),
    });

    assert_eq!(
        w.state.windows[&win].profile_id, work,
        "the first Reopen Closed Tab goes back to the profile the close left"
    );
    assert_eq!(w.active_url(&win), "https://video.test/");
    assert!(
        w.state
            .closed
            .tabs
            .iter()
            .any(|c| c.tab.url == "https://older-personal.test/"),
        "the older close is still waiting its turn"
    );
    check_invariants(&w.state);
}

#[test]
fn a_tab_opened_in_the_background_does_not_make_its_profile_the_next_one_shown() {
    let mut w = World::new();
    let win = w.open();
    let personal = w.default_profile();
    w.open_tab(&win, "https://personal.test/");
    let school = profile(&mut w, "School");
    let work = profile(&mut w, "Work");
    switch(&mut w, &win, &school);
    let school_tab = w.open_tab(&win, "https://school.test/");
    switch(&mut w, &win, &work);
    w.open_tab(&win, "https://work.test/");
    w.act(Action::NewTab {
        window: win.clone(),
        tab: NewTab {
            url: Some("https://background.test/".into()),
            profile: Some(personal),
            background: true,
            ..NewTab::default()
        },
    });
    assert_eq!(w.state.windows[&win].profile_id, work);
    let work_tabs = shown_tabs(&w, &win);

    close_last(&mut w, work_tabs);

    assert_eq!(w.state.windows[&win].profile_id, school);
    assert_eq!(w.active(&win), school_tab);
    check_invariants(&w.state);
}

fn sleeping_pin(w: &mut World, window: &WindowId, url: &str) -> TabId {
    let tab = w.open_tab(window, url);
    w.act(Action::PinTabs {
        tabs: vec![tab.clone()],
        pin: Some(TabPin::TILE),
    });
    w.close(&[&tab]);
    assert!(
        w.state.tabs[&tab].page.is_asleep(),
        "closing a pinned tab only puts it to sleep"
    );
    tab
}

fn closed_url(w: &World, url: &str) -> bool {
    w.state.closed.tabs.iter().any(|c| c.tab.url == url)
}

#[test]
fn reopen_after_a_blank_card_switched_the_profile_brings_back_the_page_closed_before_it() {
    let mut w = World::new();
    let win = w.open();
    let personal = w.default_profile();
    let work = profile(&mut w, "Work");
    switch(&mut w, &win, &work);
    w.open_tab(&win, "https://work.test/");
    switch(&mut w, &win, &personal);
    w.open_tab(&win, "https://personal.test/");
    let personal_tabs = shown_tabs(&w, &win);
    w.close(&personal_tabs.iter().collect::<Vec<_>>());
    assert_eq!(w.state.windows[&win].profile_id, personal);
    let blank = shown_tabs(&w, &win);
    close_last(&mut w, blank);
    assert_eq!(w.state.windows[&win].profile_id, work);

    w.act(Action::ReopenClosed {
        window: Some(win.clone()),
    });

    assert_eq!(w.state.windows[&win].profile_id, personal);
    assert_eq!(w.active_url(&win), "https://personal.test/");
    check_invariants(&w.state);
}

#[test]
fn a_background_tab_into_a_profile_this_window_never_showed_does_not_outrank_one_it_did() {
    let mut w = World::new();
    let win = w.open();
    let personal = w.default_profile();
    let personal_tab = w.open_tab(&win, "https://personal.test/");
    let school = profile(&mut w, "School");
    let work = profile(&mut w, "Work");
    switch(&mut w, &win, &work);
    w.open_tab(&win, "https://work.test/");
    w.act(Action::NewTab {
        window: win.clone(),
        tab: NewTab {
            url: Some("https://school.test/".into()),
            profile: Some(school),
            background: true,
            ..NewTab::default()
        },
    });
    let work_tabs = shown_tabs(&w, &win);

    close_last(&mut w, work_tabs);

    assert_eq!(w.state.windows[&win].profile_id, personal);
    assert_eq!(w.active(&win), personal_tab);
    check_invariants(&w.state);
}

#[test]
fn closing_the_last_open_pages_of_two_profiles_together_closes_the_window_without_waking_a_pin() {
    let mut w = World::new();
    let win = w.open();
    let other = w.open();
    w.open_tab(&other, "https://keep.test/");
    let personal = w.default_profile();
    let pin = sleeping_pin(&mut w, &win, "https://pin.test/");
    let personal_page = w.open_tab(&win, "https://personal.test/");
    let work = profile(&mut w, "Work");
    switch(&mut w, &win, &work);
    w.open_tab(&win, "https://work.test/");
    let mut closing = shown_tabs(&w, &win);
    closing.push(personal_page);
    assert!(w.state.tabs[&pin].profile_id == personal);

    close_last(&mut w, closing);

    assert!(
        !w.state.windows.contains_key(&win),
        "only a sleeping pin is left, so the window closes"
    );
    assert!(
        w.state.tabs.get(&pin).is_none_or(|t| t.page.is_asleep()),
        "the sleeping pin is never woken"
    );
}

#[test]
fn two_profiles_with_only_sleeping_pins_left_close_the_window_instead_of_trading_blank_cards() {
    let mut w = World::new();
    let win = w.open();
    let other = w.open();
    w.open_tab(&other, "https://keep.test/");
    let personal_pin = sleeping_pin(&mut w, &win, "https://personal-pin.test/");
    let work = profile(&mut w, "Work");
    switch(&mut w, &win, &work);
    let work_pin = sleeping_pin(&mut w, &win, "https://work-pin.test/");
    let blanks: Vec<TabId> = shown_tabs(&w, &win)
        .into_iter()
        .filter(|t| !w.state.tabs[t].is_pinned())
        .collect();
    assert!(!blanks.is_empty());

    close_last(&mut w, blanks);

    assert!(!w.state.windows.contains_key(&win));
    for pin in [personal_pin, work_pin] {
        assert!(w.state.tabs.get(&pin).is_none_or(|t| t.page.is_asleep()));
    }
}

#[test]
fn reopening_the_closed_window_keeps_undo_for_the_profile_it_left() {
    let mut w = World::new();
    let win = w.open();
    let personal = w.default_profile();
    w.open_tab(&win, "https://personal.test/");
    let work = profile(&mut w, "Work");
    switch(&mut w, &win, &work);
    w.open_tab(&win, "https://video.test/");
    let work_tabs = shown_tabs(&w, &win);
    close_last(&mut w, work_tabs);
    assert_eq!(w.state.windows[&win].profile_id, personal);
    let before: Vec<WindowId> = w.state.windows.keys().cloned().collect();
    w.act(Action::CloseWindow {
        window: win.clone(),
    });
    w.act(Action::ReopenClosed { window: None });
    let reopened = w
        .state
        .windows
        .keys()
        .find(|id| !before.contains(id) || **id == win)
        .cloned()
        .expect("the window is back");
    assert_eq!(w.state.windows[&reopened].profile_id, personal);

    w.act(Action::ReopenClosed {
        window: Some(reopened.clone()),
    });

    assert_eq!(w.state.windows[&reopened].profile_id, work);
    assert_eq!(w.active_url(&reopened), "https://video.test/");
    check_invariants(&w.state);
}

#[test]
fn clear_recently_closed_clears_what_reopen_and_history_offer_after_a_switch() {
    let mut w = World::new();
    let win = w.open();
    w.open_tab(&win, "https://personal.test/");
    let work = profile(&mut w, "Work");
    switch(&mut w, &win, &work);
    w.open_tab(&win, "https://video.test/");
    let work_tabs = shown_tabs(&w, &win);
    close_last(&mut w, work_tabs);
    assert!(closed_url(&w, "https://video.test/"));

    w.act(Action::ClearRecentlyClosed {
        window: Some(win.clone()),
    });

    assert!(!closed_url(&w, "https://video.test/"));
    assert!(
        w.try_act(Action::ReopenClosed {
            window: Some(win.clone()),
        })
        .is_err(),
        "nothing is left to reopen in this window"
    );
}

fn close_profile(w: &mut World, window: &WindowId) {
    let tabs = shown_tabs(w, window);
    close_last(w, tabs);
}

#[test]
fn undo_for_the_profile_a_window_left_stays_with_that_window() {
    let mut w = World::new();
    let first = w.open();
    let personal = w.default_profile();
    w.open_tab(&first, "https://personal.test/");
    let work = profile(&mut w, "Work");
    switch(&mut w, &first, &work);
    w.open_tab(&first, "https://video.test/");
    close_profile(&mut w, &first);
    assert_eq!(w.state.windows[&first].profile_id, personal);
    let second = w.open();
    switch(&mut w, &second, &work);
    w.open_tab(&second, "https://stay.test/");
    let elsewhere = w.open_tab(&second, "https://elsewhere.test/");
    w.close(&[&elsewhere]);

    let offered = match w.state.newest_closed(Some(&first)) {
        Some(ardia_state::closed::ClosedEntry::Tab(c)) => c.tab.url.clone(),
        _ => String::new(),
    };
    assert_eq!(
        offered, "https://video.test/",
        "⇧⌘T in the first window offers its own close, not the other window's"
    );
    w.act(Action::ClearRecentlyClosed {
        window: Some(first.clone()),
    });

    assert!(!closed_url(&w, "https://video.test/"));
    assert!(
        closed_url(&w, "https://elsewhere.test/"),
        "the other window's close stays for that window"
    );
    check_invariants(&w.state);
}

#[test]
fn two_closes_in_a_row_undo_one_profile_at_a_time() {
    let mut w = World::new();
    let win = w.open();
    let personal = w.default_profile();
    w.open_tab(&win, "https://personal.test/");
    let school = profile(&mut w, "School");
    let work = profile(&mut w, "Work");
    switch(&mut w, &win, &school);
    w.open_tab(&win, "https://school.test/");
    switch(&mut w, &win, &work);
    w.open_tab(&win, "https://work.test/");
    close_profile(&mut w, &win);
    assert_eq!(w.state.windows[&win].profile_id, school);
    close_profile(&mut w, &win);
    assert_eq!(w.state.windows[&win].profile_id, personal);

    w.act(Action::ReopenClosed {
        window: Some(win.clone()),
    });
    assert_eq!(w.state.windows[&win].profile_id, school);
    assert_eq!(w.active_url(&win), "https://school.test/");
    w.act(Action::ReopenClosed {
        window: Some(win.clone()),
    });

    assert_eq!(w.state.windows[&win].profile_id, work);
    assert_eq!(w.active_url(&win), "https://work.test/");
    check_invariants(&w.state);
}

#[test]
fn a_session_saved_before_profiles_left_at_still_skips_a_background_only_profile() {
    let mut w = World::new();
    let win = w.open();
    let personal = w.default_profile();
    let personal_tab = w.open_tab(&win, "https://personal.test/");
    let school = profile(&mut w, "School");
    let work = profile(&mut w, "Work");
    switch(&mut w, &win, &work);
    w.open_tab(&win, "https://work.test/");
    w.act(Action::NewTab {
        window: win.clone(),
        tab: NewTab {
            url: Some("https://school.test/".into()),
            profile: Some(school),
            background: true,
            ..NewTab::default()
        },
    });
    for window in std::sync::Arc::make_mut(&mut w.state.windows).values_mut() {
        std::sync::Arc::make_mut(window).profiles_left_at.clear();
    }

    close_profile(&mut w, &win);

    assert_eq!(w.state.windows[&win].profile_id, personal);
    assert_eq!(w.active(&win), personal_tab);
}

#[test]
fn a_running_top_app_in_another_profile_keeps_the_window_open() {
    let mut w = World::new();
    let win = w.open();
    let personal = w.default_profile();
    let app = w.open_tab(&win, "https://app.test/");
    w.act(Action::PinTabs {
        tabs: vec![app.clone()],
        pin: Some(TabPin::TILE),
    });
    w.act(Action::UpdatePage {
        tab: app.clone(),
        update: PageUpdate {
            url: Some("https://app.test/".into()),
            ..PageUpdate::default()
        },
    });
    for tab in shown_tabs(&w, &win) {
        if tab != app {
            w.close(&[&tab]);
        }
    }
    assert!(w.state.tabs[&app].page.has_page());
    let work = profile(&mut w, "Work");
    switch(&mut w, &win, &work);
    w.open_tab(&win, "https://work.test/");

    close_profile(&mut w, &win);

    assert!(w.state.windows.contains_key(&win));
    assert_eq!(w.state.windows[&win].profile_id, personal);
    assert_eq!(w.active(&win), app);
}

#[test]
fn a_closed_group_of_the_profile_left_is_offered_and_cleared_together() {
    let mut w = World::new();
    let win = w.open();
    w.open_tab(&win, "https://personal.test/");
    let work = profile(&mut w, "Work");
    switch(&mut w, &win, &work);
    let one = w.open_tab(&win, "https://one.test/");
    let two = w.open_tab(&win, "https://two.test/");
    w.act(Action::CreateGroup {
        tabs: vec![one, two],
        name: "Trip".into(),
    });
    let group = w
        .state
        .groups
        .values()
        .find(|g| g.window_id == win)
        .map(|g| g.id.clone())
        .expect("a group");
    w.act(Action::CloseGroup { group });
    assert_eq!(w.state.closed.groups.len(), 1);
    close_profile(&mut w, &win);
    assert_ne!(w.state.windows[&win].profile_id, work);
    assert!(matches!(
        w.state.newest_closed(Some(&win)),
        Some(ardia_state::closed::ClosedEntry::Group(_))
    ));

    w.act(Action::ClearRecentlyClosed {
        window: Some(win.clone()),
    });

    assert!(
        w.state.closed.groups.is_empty(),
        "Clear takes the group ⇧⌘T would have reopened"
    );
}

fn loaded(w: &mut World, tab: &TabId) {
    let url = w.state.tabs[tab].url.clone();
    w.act(Action::UpdatePage {
        tab: tab.clone(),
        update: PageUpdate {
            url: Some(url),
            ..PageUpdate::default()
        },
    });
    assert!(w.state.tabs[tab].page.has_page());
}

fn newest_offered_url(w: &World, window: &WindowId) -> String {
    match w.state.newest_closed(Some(window)) {
        Some(ardia_state::closed::ClosedEntry::Tab(c)) => c.tab.url.clone(),
        _ => String::new(),
    }
}

#[test]
fn reopening_a_closed_pin_of_a_stacked_profile_keeps_the_rest_of_the_stack() {
    let mut w = World::new();
    let win = w.open();
    let first = w.default_profile();
    let second = profile(&mut w, "Second");
    let third = profile(&mut w, "Third");
    switch(&mut w, &win, &third);
    w.open_tab(&win, "https://third.test/");
    switch(&mut w, &win, &second);
    w.open_tab(&win, "https://second.test/");
    switch(&mut w, &win, &first);
    let pin = w.open_tab(&win, "https://pin.test/");
    w.act(Action::PinTabs {
        tabs: vec![pin.clone()],
        pin: Some(TabPin::TILE),
    });
    loaded(&mut w, &pin);
    w.close(&[&pin]);
    assert!(w.state.tabs[&pin].page.is_asleep());
    let pin_entry = w
        .state
        .closed
        .tabs
        .iter()
        .find(|c| c.tab.url == "https://pin.test/")
        .map(|c| c.id.clone())
        .expect("the closed pin is in Recently Closed");
    w.open_tab(&win, "https://first.test/");
    let regular: Vec<TabId> = shown_tabs(&w, &win)
        .into_iter()
        .filter(|t| !w.state.tabs[t].is_pinned())
        .collect();
    close_last(&mut w, regular);
    assert_eq!(w.state.windows[&win].profile_id, second);
    close_profile(&mut w, &win);
    assert_eq!(w.state.windows[&win].profile_id, third);

    w.act(Action::RestoreClosed {
        id: pin_entry,
        window: Some(win.clone()),
    });

    assert_eq!(w.state.windows[&win].profile_id, first);
    assert_eq!(
        newest_offered_url(&w, &win),
        "https://second.test/",
        "the second profile's close is still offered after the pin came back"
    );
    check_invariants(&w.state);
}

#[test]
fn cmd_w_closes_a_window_whose_profiles_hold_only_running_top_apps() {
    let mut w = World::new();
    let win = w.open();
    let work = profile(&mut w, "Work");
    for (index, profile) in [None, Some(work)].into_iter().enumerate() {
        if let Some(profile) = profile {
            switch(&mut w, &win, &profile);
        }
        let app = w.open_tab(&win, &format!("https://app{index}.test/"));
        w.act(Action::PinTabs {
            tabs: vec![app.clone()],
            pin: Some(TabPin::TILE),
        });
        loaded(&mut w, &app);
        w.act(Action::ActivateTab { tab: app.clone() });
        for tab in shown_tabs(&w, &win) {
            if tab != app && !w.state.tabs[&tab].is_pinned() {
                w.close(&[&tab]);
            }
        }
    }

    for _ in 0..12 {
        let Some(active) = w.state.active_tab(win.as_str()).map(|t| t.id.clone()) else {
            break;
        };
        let leaves_empty = w.state.leaves_empty_window(&active);
        w.act(Action::CloseTabs {
            tabs: vec![active],
            last_closes_window: !leaves_empty,
        });
    }

    assert!(
        !w.state.windows.contains_key(&win),
        "⌘W ends by closing the window instead of trading Top Apps between profiles"
    );
}

#[test]
fn a_pin_mirrored_from_another_window_does_not_rank_its_profile_first_in_an_old_session() {
    let mut w = World::new();
    let win = w.open();
    let personal = w.default_profile();
    let school = profile(&mut w, "School");
    let work = profile(&mut w, "Work");
    switch(&mut w, &win, &school);
    w.open_tab(&win, "https://school.test/");
    switch(&mut w, &win, &personal);
    let personal_tab = w.open_tab(&win, "https://personal.test/");
    switch(&mut w, &win, &work);
    w.open_tab(&win, "https://work.test/");
    let other = w.open();
    switch(&mut w, &other, &school);
    let pinned = w.open_tab(&other, "https://pinned.test/");
    w.act(Action::PinTabs {
        tabs: vec![pinned],
        pin: Some(TabPin::TILE),
    });
    assert!(
        w.state
            .tabs
            .values()
            .any(|t| t.window_id == win && t.profile_id == school && t.is_pinned()),
        "the pin shows up in the first window too"
    );
    for window in std::sync::Arc::make_mut(&mut w.state.windows).values_mut() {
        std::sync::Arc::make_mut(window).profiles_left_at.clear();
    }

    close_profile(&mut w, &win);

    assert_eq!(w.state.windows[&win].profile_id, personal);
    assert_eq!(w.active(&win), personal_tab);
}
