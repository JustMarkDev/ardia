use crate::common::{World, check_invariants, reloaded};
use ardia_state::actions::{Action, PageUpdate};
use ardia_state::closed::MAX_CLOSED_TABS;
use ardia_state::ids::{IdGen, ProfileId, TabId, WindowId};
use ardia_state::windows::WindowKind;

fn open_in(w: &mut World, kind: WindowKind, profile: Option<ProfileId>) -> WindowId {
    w.act(Action::OpenWindow {
        kind,
        profile,
        url: Some("https://start.example/".into()),
        frame: None,
    })
    .window
    .expect("a window")
}

fn close_three(w: &mut World, window: &WindowId, prefix: &str) {
    for name in ["a", "b", "c"] {
        let tab = w.open_tab(window, &format!("{prefix}{name}.example"));
        w.close(&[&tab]);
    }
}

fn closed_for(w: &World, profile: &ProfileId) -> usize {
    w.state
        .closed
        .tabs
        .iter()
        .filter(|c| &c.tab.profile_id == profile)
        .count()
}

#[test]
fn clearing_empties_the_windows_profile_list_saves_it_and_leaves_other_profiles() {
    let mut w = World::new();
    let home = w.open();
    let work = w.create_profile("Work");
    let other = open_in(&mut w, WindowKind::Main, Some(work.clone()));
    close_three(&mut w, &home, "home-");
    close_three(&mut w, &other, "work-");
    let home_profile = w.default_profile();
    assert_eq!(closed_for(&w, &home_profile), 3);
    let outcome = w.act(Action::ClearRecentlyClosed {
        window: Some(home.clone()),
    });
    assert!(outcome.changes.persists_session());
    assert_eq!(closed_for(&w, &home_profile), 0);
    assert_eq!(closed_for(&w, &work), 3);
    assert!(
        w.try_act(Action::ReopenClosed {
            window: Some(home.clone())
        })
        .is_err(),
        "⇧⌘T reopens nothing in the cleared profile"
    );
    let again = reloaded(&w.state, w.now);
    assert_eq!(again.closed.tabs.len(), w.state.closed.tabs.len());
    let quiet = w.act(Action::ClearRecentlyClosed {
        window: Some(home.clone()),
    });
    assert!(
        !quiet.changes.persists_session(),
        "an empty list changes nothing"
    );
    check_invariants(&w.state);
}

#[test]
fn a_private_window_clears_nothing() {
    let mut w = World::new();
    let home = w.open();
    close_three(&mut w, &home, "p-home-");
    let secret = open_in(&mut w, WindowKind::Incognito, None);
    let tab = w.open_tab(&secret, "secret-closed.example");
    w.close(&[&tab]);
    let before = w.state.closed.tabs.len();
    w.act(Action::ClearRecentlyClosed {
        window: Some(secret.clone()),
    });
    assert_eq!(w.state.closed.tabs.len(), before);
}

#[test]
fn little_ardia_clears_its_own_profiles_list_only() {
    let mut w = World::new();
    let main = w.open();
    let work = w.create_profile("Work");
    let little = open_in(&mut w, WindowKind::LittleArdia, Some(work.clone()));
    close_three(&mut w, &main, "l-main-");
    let work_window = open_in(&mut w, WindowKind::Main, Some(work.clone()));
    close_three(&mut w, &work_window, "l-work-");
    w.act(Action::CloseWindow {
        window: work_window.clone(),
    });
    let main_before = closed_for(&w, &w.default_profile());
    w.act(Action::ClearRecentlyClosed {
        window: Some(little),
    });
    assert_eq!(closed_for(&w, &work), 0);
    assert!(
        w.state
            .closed
            .windows
            .iter()
            .all(|c| c.window.profile_id.as_ref() != Some(&work))
    );
    assert_eq!(closed_for(&w, &w.default_profile()), main_before);
}

#[test]
fn with_no_window_open_the_window_the_dock_brings_back_is_kept() {
    let mut w = World::new();
    let last = w.open();
    let tab = w.open_tab(&last, "kept-closed.example");
    w.close(&[&tab]);
    w.act(Action::CloseWindow {
        window: last.clone(),
    });
    let kept = w
        .state
        .closed
        .windows
        .last()
        .map(|c| (c.id.clone(), c.last_window));
    let before = (w.state.closed.tabs.len(), w.state.closed.windows.len());
    w.act(Action::ClearRecentlyClosed { window: None });
    assert_eq!(
        (w.state.closed.tabs.len(), w.state.closed.windows.len()),
        before,
        "with no window there is nothing to clear"
    );
    assert_eq!(
        w.state
            .closed
            .windows
            .last()
            .map(|c| (c.id.clone(), c.last_window)),
        kept
    );
}

#[test]
fn a_reopened_tab_uses_its_own_id_once_the_engine_takes_its_page() {
    let mut w = World::new();
    let home = w.open();
    let first = w.open_tab(&home, "https://history.example/");
    w.close(&[&first]);
    w.act(Action::ReopenClosed {
        window: Some(home.clone()),
    });
    let reopened = w.active(&home);
    assert_ne!(reopened, first);
    let pending = |w: &World| {
        w.state
            .tab(reopened.as_str())
            .and_then(|t| t.page.pending_restore().map(str::to_owned))
    };
    assert_eq!(pending(&w).as_deref(), Some(first.as_str()));
    let bound = w.act(Action::UpdatePage {
        tab: reopened.clone(),
        update: PageUpdate {
            engine_tab_id: Some(Some("7".into())),
            ..PageUpdate::default()
        },
    });
    assert_eq!(
        pending(&w),
        None,
        "the engine took the closed tab's history"
    );
    assert!(
        bound.changes.persists_session(),
        "the next launch reads the tab's own history"
    );
    w.close(&[&reopened]);
    let entry = w.state.closed.tabs.last().expect("closed again");
    assert_eq!(entry.tab_id.as_ref(), Some(&reopened));
    assert_eq!(
        entry.restore_from, None,
        "the next reopen takes what this tab's own close recorded"
    );
    check_invariants(&w.state);
}

fn open_many(w: &mut World, window: &WindowId, count: usize, prefix: &str) -> Vec<TabId> {
    (0..count)
        .map(|n| w.open_tab(window, &format!("https://{prefix}{n}.example/")))
        .collect()
}

#[test]
fn undoing_a_clear_of_more_tabs_than_the_list_keeps_brings_every_tab_back() {
    let mut w = World::new();
    let window = open_in(&mut w, WindowKind::Main, None);
    open_many(&mut w, &window, MAX_CLOSED_TABS + 10, "tab-");
    let before = w.order(&window);
    w.act(Action::ClearUnpinned {
        window: window.clone(),
    });
    assert!(w.order(&window).len() < before.len());
    w.act(Action::UndoClear {
        window: window.clone(),
    });
    assert_eq!(w.order(&window), before);
    check_invariants(&w.state);
}

#[test]
fn every_tab_of_a_big_close_reopens_even_after_another_close_and_a_restart() {
    let mut w = World::new();
    let window = open_in(&mut w, WindowKind::Main, None);
    let kept = w.open_tab(&window, "https://kept.example/");
    let extra = w.open_tab(&window, "https://extra.example/");
    let many = open_many(&mut w, &window, MAX_CLOSED_TABS + 10, "tab-");
    let mut urls = w.urls(&window);
    w.close(&many.iter().collect::<Vec<_>>());
    w.close(&[&extra]);
    let mut w = World::from_state(reloaded(&w.state, w.now));
    w.ids = IdGen::with_launch("restarted");
    assert!(w.state.tab(kept.as_str()).is_some());
    for _ in 0..=many.len() {
        w.act(Action::ReopenClosed {
            window: Some(window.clone()),
        });
    }
    let mut back = w.urls(&window);
    urls.sort();
    back.sort();
    assert_eq!(back, urls);
    check_invariants(&w.state);
}

#[test]
fn the_list_holds_one_whole_big_close_and_drops_it_whole() {
    let mut w = World::new();
    let window = open_in(&mut w, WindowKind::Main, None);
    let big = MAX_CLOSED_TABS + 10;
    for prefix in ["first-", "second-"] {
        let tabs = open_many(&mut w, &window, big, prefix);
        w.close(&tabs.iter().collect::<Vec<_>>());
        assert_eq!(w.state.closed.tabs.len(), big);
        assert!(
            w.state
                .closed
                .tabs
                .iter()
                .all(|c| c.tab.url.contains(prefix))
        );
    }
    let singles = open_many(&mut w, &window, MAX_CLOSED_TABS, "single-");
    for tab in &singles {
        w.close(&[tab]);
    }
    assert_eq!(w.state.closed.tabs.len(), MAX_CLOSED_TABS);
}
