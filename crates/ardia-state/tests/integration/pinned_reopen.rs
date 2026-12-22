use std::sync::Arc;

use crate::common;
use crate::common::{World, check_invariants};
use ardia_state::actions::{Action, PageUpdate, keeps_last_page, left_home, same_address};
use ardia_state::model::{TabPage, TabPin};
use ardia_state::tabs::Tab;
use ardia_state::windows::WindowKind;
use ardia_state::{ProfileId, TabId, WindowId};

const HOME: &str = "https://app.example.com/#/home";
const AWAY: &str = "https://app.example.com/#/settings";

fn window_at(w: &mut World, url: &str) -> WindowId {
    w.act(Action::OpenWindow {
        kind: WindowKind::Main,
        profile: None,
        url: Some(url.to_owned()),
        frame: None,
    })
    .window
    .unwrap()
}

fn move_to(w: &mut World, id: &TabId, url: &str) {
    w.act(Action::UpdatePage {
        tab: id.clone(),
        update: PageUpdate {
            url: Some(url.to_owned()),
            title: Some("Settings".into()),
            ..PageUpdate::default()
        },
    });
}

fn reopen_setting(w: &mut World, on: bool) {
    w.set_setting("pinnedTabsReopenAtPinnedUrl", on);
}

fn pinned_at(w: &mut World, home: &str, now: &str) -> (WindowId, TabId) {
    let win = window_at(w, "https://a.com/");
    let p = w.open_tab(&win, home);
    w.set_pin(&p, Some(TabPin::TILE));
    w.act(Action::ActivateTab { tab: p.clone() });
    assert_eq!(w.state.tabs[&p].pinned_url.as_deref(), Some(home));
    if now != home {
        move_to(w, &p, now);
    }
    (win, p)
}

fn close(w: &mut World, id: &TabId) -> Vec<(&'static str, u64)> {
    w.act(Action::CloseTabs {
        tabs: vec![id.clone()],
        last_closes_window: false,
    })
    .counts
}

fn copy_in(w: &World, win: &WindowId, home: &str) -> Option<TabId> {
    w.state
        .view_tabs(win.as_str(), None)
        .into_iter()
        .find(|t| t.pinned_url.as_deref() == Some(home))
        .map(|t| t.id.clone())
}

fn set_page(w: &mut World, id: &TabId, page: TabPage) {
    let tabs = Arc::make_mut(&mut w.state.tabs);
    Arc::make_mut(tabs.get_mut(id).unwrap()).page = page;
}

#[test]
fn a_pinned_tab_on_another_hash_route_goes_back_to_its_pinned_url_when_closed() {
    let mut w = World::new();
    let (_, p) = pinned_at(&mut w, HOME, AWAY);
    let counts = close(&mut w, &p);
    let tile = &w.state.tabs[&p];
    assert_eq!(tile.url, HOME);
    assert_eq!(tile.pinned_url.as_deref(), Some(HOME));
    assert!(tile.page.is_asleep());
    assert_eq!(tile.page.wake, None, "it loads the pinned URL fresh");
    assert_eq!(counts, [("pinned_closes_back_to_pinned_url", 1)]);
    check_invariants(&w.state);
}

#[test]
fn with_reopen_at_pinned_url_off_a_closed_pinned_tab_keeps_the_page_it_showed() {
    let mut w = World::new();
    let (_, p) = pinned_at(&mut w, HOME, AWAY);
    reopen_setting(&mut w, false);
    let counts = close(&mut w, &p);
    let tile = &w.state.tabs[&p];
    assert_eq!(tile.url, AWAY);
    assert_eq!(
        tile.pinned_url.as_deref(),
        Some(HOME),
        "its pinned URL is unchanged"
    );
    assert_eq!(counts, [("pinned_closes_kept_last_page", 1)]);
    check_invariants(&w.state);
}

#[test]
fn a_pinned_close_at_home_counts_neither_choice() {
    let mut w = World::new();
    let (_, p) = pinned_at(&mut w, HOME, HOME);
    assert!(close(&mut w, &p).is_empty());
}

#[test]
fn one_pinned_tabs_own_choice_wins_over_the_setting_both_ways() {
    let mut w = World::new();
    let (_, p) = pinned_at(&mut w, HOME, AWAY);
    let out = w.act(Action::ToggleReopenAtPinnedUrl { tab: p.clone() });
    assert_eq!(out.counts, [("pinned_reopen_choices_changed", 1)]);
    close(&mut w, &p);
    assert_eq!(
        w.state.tabs[&p].url, AWAY,
        "kept its last page although the setting is on"
    );

    let mut w = World::new();
    let (_, p) = pinned_at(&mut w, HOME, AWAY);
    reopen_setting(&mut w, false);
    w.act(Action::ToggleReopenAtPinnedUrl { tab: p.clone() });
    close(&mut w, &p);
    assert_eq!(
        w.state.tabs[&p].url, HOME,
        "went home although the setting is off"
    );
}

#[test]
fn a_regular_tab_has_no_reopen_choice() {
    let mut w = World::new();
    let win = w.open();
    let t = w.open_tab(&win, "https://a.com/");
    assert!(
        w.try_act(Action::ToggleReopenAtPinnedUrl { tab: t })
            .is_err()
    );
}

#[test]
fn a_second_windows_copy_of_the_pinned_tab_carries_its_choice() {
    let mut w = World::new();
    let (_, p) = pinned_at(&mut w, HOME, AWAY);
    w.act(Action::ToggleReopenAtPinnedUrl { tab: p });
    let n = w.open();
    let copy = copy_in(&w, &n, HOME).expect("the pinned tab is mirrored");
    assert_eq!(w.state.tabs[&copy].reopen_at_pinned_url, Some(false));
}

#[test]
fn addresses_that_differ_only_in_their_fragment_differ_and_a_trailing_slash_does_not() {
    assert!(!same_address(HOME, AWAY));
    assert!(same_address("https://a.com/", "https://a.com"));
    assert!(same_address("https://a.com/x#", "https://a.com/x"));
    assert!(same_address("https://a.com/x#top", "https://a.com/x#top"));
}

fn pinned_tab(url: &str, home: &str) -> Tab {
    let mut tab = Tab::new(
        TabId::new("t"),
        WindowId::new("w"),
        ProfileId::default_profile(),
        url,
        0,
    );
    tab.pinned_url = Some(home.to_owned());
    tab
}

#[test]
fn a_hash_route_leaves_home_and_a_page_anchor_or_tracking_tag_does_not() {
    let inbox = "https://mail.google.com/mail/u/0/#inbox";
    let away = |url: &str, home: &str| left_home(&pinned_tab(url, home));
    assert!(away(
        "https://mail.google.com/mail/u/0/#inbox/FMfcgzQZT",
        inbox
    ));
    assert!(away("https://mail.google.com/mail/u/0/#sent", inbox));
    assert!(!away(inbox, inbox));
    assert!(away(
        "https://app.example.com/#/settings",
        "https://app.example.com/"
    ));
    assert!(away(
        "https://app.example.com/#!/settings",
        "https://app.example.com/"
    ));
    assert!(!away(
        "https://app.example.com/#/",
        "https://app.example.com/"
    ));
    assert!(!away(
        "https://app.example.com/#!/",
        "https://app.example.com/"
    ));
    assert!(!away(
        "https://app.example.com/",
        "https://app.example.com/#/"
    ));
    assert!(!away(
        "https://en.wikipedia.org/wiki/Cat#Diet",
        "https://en.wikipedia.org/wiki/Cat"
    ));
    assert!(!away("https://a.com/x?utm_source=feed", "https://a.com/x"));
    assert!(away("https://a.com/y", "https://a.com/x"));
}

#[test]
fn a_pinned_tab_at_a_page_anchor_still_goes_home_or_keeps_that_page_when_closed() {
    let home = "https://en.wikipedia.org/wiki/Cat";
    let anchor = "https://en.wikipedia.org/wiki/Cat#Diet";

    let mut w = World::new();
    let (_, p) = pinned_at(&mut w, home, anchor);
    assert_eq!(close(&mut w, &p), [("pinned_closes_back_to_pinned_url", 1)]);
    assert_eq!(w.state.tabs[&p].url, home);

    let mut w = World::new();
    reopen_setting(&mut w, false);
    let (_, p) = pinned_at(&mut w, home, anchor);
    assert!(keeps_last_page(&w.state.settings, &w.state.tabs[&p]));
    assert_eq!(close(&mut w, &p), [("pinned_closes_kept_last_page", 1)]);
    assert_eq!(w.state.tabs[&p].url, anchor);
    check_invariants(&w.state);
}

fn two_pins(w: &mut World) -> (WindowId, TabId) {
    let win = window_at(w, "https://a.com/");
    let p = w.open_tab(&win, HOME);
    let other = w.open_tab(&win, "https://mail.example.com/");
    for t in [&p, &other] {
        w.set_pin(t, Some(TabPin::TILE));
    }
    w.act(Action::ActivateTab { tab: p.clone() });
    move_to(w, &p, AWAY);
    (win, p)
}

#[test]
fn with_it_off_closing_the_pins_last_window_parks_it_on_its_last_page_and_the_next_window_gets_it()
{
    let mut w = World::new();
    reopen_setting(&mut w, false);
    let (win, _) = two_pins(&mut w);
    w.act(Action::CloseWindow { window: win });
    let n = w.open();
    let back = copy_in(&w, &n, HOME).expect("the pin comes back");
    assert_eq!(w.state.tabs[&back].url, AWAY);
}

#[test]
fn with_it_on_parking_still_takes_the_pin_home_hash_routes_included() {
    let mut w = World::new();
    let (win, _) = two_pins(&mut w);
    w.act(Action::CloseWindow { window: win });
    let n = w.open();
    let back = copy_in(&w, &n, HOME).expect("the pin comes back");
    assert_eq!(w.state.tabs[&back].url, HOME);
}

#[test]
fn with_it_off_a_sleeping_copy_in_a_second_window_takes_the_kept_route() {
    let mut w = World::new();
    let (first, _) = pinned_at(&mut w, HOME, AWAY);
    reopen_setting(&mut w, false);
    let p = copy_in(&w, &first, HOME).unwrap();
    let second = w.open();
    let copy = copy_in(&w, &second, HOME).unwrap();
    assert!(!w.state.tabs[&copy].page.has_page());
    close(&mut w, &p);
    assert_eq!(w.state.tabs[&p].url, AWAY);
    assert_eq!(
        w.state.tabs[&copy].url, AWAY,
        "the sleeping copy takes the kept route"
    );
    check_invariants(&w.state);
}

#[test]
fn with_it_off_closing_again_at_the_pinned_url_brings_the_sleeping_copy_home_too() {
    let mut w = World::new();
    let (first, _) = pinned_at(&mut w, HOME, AWAY);
    reopen_setting(&mut w, false);
    let p = copy_in(&w, &first, HOME).unwrap();
    let second = w.open();
    let copy = copy_in(&w, &second, HOME).unwrap();
    close(&mut w, &p);
    assert_eq!(w.state.tabs[&copy].url, AWAY);
    w.act(Action::ActivateTab { tab: p.clone() });
    move_to(&mut w, &p, HOME);
    close(&mut w, &p);
    assert_eq!(w.state.tabs[&p].url, HOME);
    assert_eq!(
        w.state.tabs[&copy].url, HOME,
        "the copy follows the page it was last closed on"
    );
}

#[test]
fn a_window_opened_after_the_close_starts_its_copy_on_the_page_the_choice_keeps() {
    for off in [true, false] {
        let mut w = World::new();
        let (_, p) = pinned_at(&mut w, HOME, AWAY);
        if off {
            reopen_setting(&mut w, false);
        }
        close(&mut w, &p);
        let later = w.open();
        let copy = copy_in(&w, &later, HOME).expect("the new window has the pin");
        let want = if off { AWAY } else { HOME };
        assert_eq!(w.state.tabs[&copy].url, want);
        assert!(!w.state.tabs[&copy].page.has_page());
    }
}

#[test]
fn a_sleeping_copy_that_takes_the_kept_page_drops_the_history_it_would_have_restored() {
    let mut w = World::new();
    let (first, _) = pinned_at(&mut w, HOME, AWAY);
    let p = copy_in(&w, &first, HOME).unwrap();
    let second = w.open();
    let copy = copy_in(&w, &second, HOME).unwrap();
    assert_eq!(w.state.tabs[&copy].url, HOME);
    reopen_setting(&mut w, false);
    set_page(
        &mut w,
        &copy,
        TabPage {
            wake: Some(format!("restore:{copy}")),
            ..TabPage::ASLEEP
        },
    );
    close(&mut w, &p);
    assert_eq!(w.state.tabs[&copy].url, AWAY);
    assert_eq!(
        w.state.tabs[&copy].page.wake, None,
        "its own old entry isn't restored"
    );
}

#[test]
fn a_hash_only_pinned_url_edit_navigates_and_moves_a_sleeping_copy_dropping_its_history() {
    let mut w = World::new();
    let (_, p) = pinned_at(&mut w, HOME, HOME);
    let second = w.open();
    let copy = copy_in(&w, &second, HOME).unwrap();
    close(&mut w, &p);
    set_page(
        &mut w,
        &copy,
        TabPage {
            wake: Some(format!("restore:{copy}")),
            ..TabPage::ASLEEP
        },
    );
    w.act(Action::SetPinnedUrl {
        tab: p.clone(),
        url: Some(AWAY.into()),
    });
    assert_eq!(
        w.state.tabs[&p].page.nav.as_deref(),
        Some(AWAY),
        "the edited tab navigates, though only the fragment changed"
    );
    move_to(&mut w, &p, AWAY);
    assert_eq!(w.state.tabs[&copy].pinned_url.as_deref(), Some(AWAY));
    assert_eq!(
        w.state.tabs[&copy].url, AWAY,
        "the copy moved with the edit"
    );
    assert_eq!(w.state.tabs[&copy].page.wake, None);
}

#[test]
fn the_reopen_choice_survives_a_session_round_trip() {
    let mut w = World::new();
    let (_, p) = pinned_at(&mut w, HOME, AWAY);
    w.act(Action::ToggleReopenAtPinnedUrl { tab: p.clone() });
    let again = common::reloaded(&w.state, w.now);
    let kept = again
        .tabs
        .values()
        .find(|t| t.pin_key() == p.as_str() || t.id == p)
        .expect("the pin survives");
    assert_eq!(kept.reopen_at_pinned_url, Some(false));
}

#[test]
fn unloading_a_frozen_copy_unloads_the_live_page_its_holder_shows() {
    let mut w = World::new();
    let (first, _) = pinned_at(&mut w, HOME, AWAY);
    let p = copy_in(&w, &first, HOME).unwrap();
    let second = w.open();
    let copy = copy_in(&w, &second, HOME).unwrap();
    w.act(Action::ActivateTab { tab: copy.clone() });
    let live: Vec<TabId> = w
        .state
        .tabs
        .values()
        .filter(|t| t.pin_key() == w.state.tabs[&p].pin_key() && t.page.has_page())
        .map(|t| t.id.clone())
        .collect();
    assert_eq!(live.len(), 1, "one live page for the pin");
    let frozen = if live[0] == p { copy } else { p };
    let out = w.act(Action::UnloadTopApp { tab: frozen });
    let holder = &w.state.tabs[&live[0]];
    assert!(!holder.page.has_page(), "the live page is unloaded");
    assert_eq!(holder.url, HOME);
    assert_eq!(out.counts, [("pinned_closes_back_to_pinned_url", 1)]);
    check_invariants(&w.state);
}

#[test]
fn parking_a_kept_pin_keeps_its_pending_restore_for_the_next_window() {
    let mut w = World::new();
    reopen_setting(&mut w, false);
    let (win, p) = two_pins(&mut w);
    set_page(
        &mut w,
        &p,
        TabPage {
            wake: Some("restore:previous-pin".into()),
            ..TabPage::ASLEEP
        },
    );
    w.act(Action::CloseWindow { window: win });
    let n = w.open();
    let back = copy_in(&w, &n, HOME).expect("the pin comes back");
    assert_eq!(w.state.tabs[&back].url, AWAY);
    assert_eq!(
        w.state.tabs[&back].page.wake.as_deref(),
        Some("restore:previous-pin"),
        "its history can still be restored"
    );
}

#[test]
fn popping_out_a_shared_top_app_keeps_the_tile_and_page_independent() {
    let mut w = World::new();
    let current = "https://app.example.com/settings";
    let (first, live) = pinned_at(&mut w, HOME, current);
    w.act(Action::ToggleReopenAtPinnedUrl { tab: live.clone() });
    w.set_setting("shareTabsAcrossWindows", true);
    let win = w.open();
    let mirror = copy_in(&w, &win, HOME).unwrap();
    w.act(Action::ActivateTab {
        tab: mirror.clone(),
    });
    assert_eq!(w.active(&win), live);
    let before = w.state.tabs[&live].clone();
    w.act(Action::PopOutTopApp { tab: live.clone() });
    let home = copy_in(&w, &win, HOME).unwrap();
    assert_eq!(w.active(&win), live);
    assert_eq!(w.state.tabs[&live].page, before.page);
    assert_eq!(w.state.tabs[&live].url, current);
    assert_eq!(w.state.tabs[&live].close_return_to.as_ref(), Some(&home));
    assert_eq!(w.state.tabs[&live].reopen_at_pinned_url, None);
    assert_eq!(w.state.tabs[&home].reopen_at_pinned_url, Some(false));
    assert_eq!(w.state.tabs[&home].pin_key(), before.pin_key());
    assert_ne!(w.state.tabs[&live].pin_key(), before.pin_key());
    assert_eq!(w.state.tabs[&home].page.navigation(), Some(HOME));
    assert_eq!(copy_in(&w, &first, HOME), Some(mirror.clone()));
    assert_eq!(w.state.tabs[&mirror].url, HOME);
    assert_eq!(
        ardia_state::pin_share::live_page_of(&w.state, &mirror),
        home
    );
    close(&mut w, &live);
    assert_eq!(copy_in(&w, &win, HOME), Some(home));
    assert!(!w.state.tabs.values().any(|t| t.url == current));
    check_invariants(&w.state);
}

#[test]
fn popping_out_a_top_app_keeps_the_tabs_it_opened_on_its_page() {
    let mut w = World::new();
    let current = "https://app.example.com/settings";
    let (window, live) = pinned_at(&mut w, HOME, current);
    let child = w.open_child(&window, &live, "https://child.example.com/", true);
    assert_eq!(w.state.tabs[&child].opener_id.as_ref(), Some(&live));
    w.act(Action::PopOutTopApp { tab: live.clone() });
    assert_ne!(copy_in(&w, &window, HOME), Some(live.clone()));
    assert_eq!(w.state.tabs[&live].url, current);
    assert_eq!(w.state.tabs[&child].opener_id, Some(live));
    check_invariants(&w.state);
}

#[test]
fn a_shared_list_copy_keeps_the_tabs_own_reopen_choice() {
    let mut w = World::new();
    let (_, p) = pinned_at(&mut w, HOME, AWAY);
    w.act(Action::ToggleReopenAtPinnedUrl { tab: p.clone() });
    w.set_pin(&p, None);
    w.set_setting("shareTabsAcrossWindows", true);
    let second = w.open();
    let copy = w
        .order(&second)
        .into_iter()
        .find(|id| w.state.tabs[id].pin_key() == p.as_str())
        .expect("the tab is listed in the second window");
    assert_eq!(w.state.tabs[&copy].reopen_at_pinned_url, Some(false));
}

#[test]
fn closing_back_to_the_pinned_url_takes_the_home_pages_title_from_history() {
    let mut w = World::new();
    let (win, p) = pinned_at(&mut w, HOME, HOME);
    let profile = w.state.windows[&win].profile_id.clone();
    w.act(Action::RecordVisit {
        profile,
        url: HOME.into(),
        title: "Home".into(),
        favicon: None,
    });
    move_to(&mut w, &p, AWAY);
    assert_eq!(w.state.tabs[&p].title, "Settings");
    close(&mut w, &p);
    assert_eq!(w.state.tabs[&p].url, HOME);
    assert_eq!(w.state.tabs[&p].title, "Home");
}

#[test]
fn a_parked_pin_never_takes_a_restore_key_another_open_tab_holds() {
    let mut w = World::new();
    reopen_setting(&mut w, false);
    let little = w
        .act(Action::OpenWindow {
            kind: WindowKind::LittleArdia,
            profile: None,
            url: Some("https://little.example/".into()),
            frame: None,
        })
        .window
        .unwrap();
    let held = w.order(&little)[0].clone();
    let (win, p) = two_pins(&mut w);
    set_page(
        &mut w,
        &p,
        TabPage {
            wake: Some(format!("restore:{held}")),
            ..TabPage::ASLEEP
        },
    );
    w.act(Action::CloseWindow { window: win });
    assert!(
        w.state.persisted.parked_pins.values().any(|p| p
            .tabs
            .iter()
            .any(|t| t.restore_from.as_deref() == Some(held.as_str()))),
        "the pin parks with its pending restore"
    );
    assert!(
        w.state.tabs.contains_key(&held),
        "the Little Ardia tab is still open"
    );
    let n = w.open();
    let back = copy_in(&w, &n, HOME).expect("the pin comes back");
    assert_eq!(
        w.state.tabs[&back].page.wake, None,
        "the open tab keeps its own restore"
    );
}

#[test]
fn parking_a_pin_sent_home_takes_the_home_title_from_history_ignoring_a_trailing_slash() {
    let mut w = World::new();
    let home = "https://app.example.com/docs/#/home";
    let win = window_at(&mut w, "https://a.com/");
    let p = w.open_tab(&win, home);
    w.set_pin(&p, Some(TabPin::TILE));
    let profile = w.state.windows[&win].profile_id.clone();
    w.act(Action::RecordVisit {
        profile,
        url: "https://app.example.com/docs#/old".into(),
        title: "Docs".into(),
        favicon: None,
    });
    w.act(Action::ActivateTab { tab: p.clone() });
    move_to(&mut w, &p, "https://app.example.com/docs/#/settings");
    w.act(Action::CloseWindow { window: win });
    let n = w.open();
    let back = copy_in(&w, &n, home).expect("the pin comes back");
    assert_eq!(w.state.tabs[&back].url, home);
    assert_eq!(w.state.tabs[&back].title, "Docs");
}
