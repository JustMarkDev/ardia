use crate::common::{World, check_invariants};
use ardia_state::actions::{Action, NewTab};
use ardia_state::ids::{TabId, WindowId};
use ardia_state::model::{Orientation, PageKind, TabPin};
use ardia_state::settings::{AfterClosingTab, SettingsPatch};
use std::sync::Arc;

struct Setup {
    w: World,
    window: WindowId,
    top_app: TabId,
    regular: TabId,
}

fn top_app_in_front() -> Setup {
    let mut w = World::new();
    let window = w.open();
    w.act(Action::UpdateSettings {
        patch: SettingsPatch::new().set("afterClosingTab", AfterClosingTab::PreviouslyActive),
        from_sync: false,
    });
    let top_app = w.open_tab(&window, "https://top-app.test/");
    w.act(Action::SetPin {
        tab: top_app.clone(),
        pin: Some(TabPin::TILE),
    });
    let regular = w.open_tab(&window, "https://regular.test/");
    w.act(Action::ActivateTab {
        tab: top_app.clone(),
    });
    Setup {
        w,
        window,
        top_app,
        regular,
    }
}

fn new_tab(w: &mut World, window: &WindowId, url: Option<&str>) -> TabId {
    w.act(Action::NewTab {
        window: window.clone(),
        tab: NewTab {
            url: url.map(str::to_owned),
            ..NewTab::default()
        },
    })
    .tab
    .expect("a new tab")
}

fn activate(w: &mut World, tab: &TabId) {
    w.act(Action::ActivateTab { tab: tab.clone() });
}

#[test]
fn closing_a_new_tab_opened_over_a_top_app_goes_back_to_the_top_app() {
    for url in [None, Some("https://typed.test/")] {
        let Setup {
            mut w,
            window,
            top_app,
            ..
        } = top_app_in_front();
        let opened = new_tab(&mut w, &window, url);
        w.close(&[&opened]);
        assert_eq!(w.active(&window), top_app, "url={url:?}");
        check_invariants(&w.state);
    }
}

fn put_to_sleep(w: &mut World, tab: &TabId, discarded: bool) {
    let tabs = Arc::make_mut(&mut w.state.tabs);
    let tab = Arc::make_mut(tabs.get_mut(tab).expect("the tab"));
    tab.page.kind = PageKind::Asleep;
    tab.live.discarded = discarded;
}

#[test]
fn closing_a_new_tab_never_wakes_a_top_app_put_to_sleep_behind_it() {
    for discarded in [false, true] {
        let Setup {
            mut w,
            window,
            top_app,
            regular,
        } = top_app_in_front();
        let opened = new_tab(&mut w, &window, None);
        put_to_sleep(&mut w, &top_app, discarded);
        w.close(&[&opened]);
        assert_eq!(w.active(&window), regular, "discarded={discarded}");
    }
}

#[test]
fn closing_a_link_opened_from_a_kept_top_app_goes_back_to_it() {
    let Setup {
        mut w,
        window,
        top_app,
        ..
    } = top_app_in_front();
    let opened = w.open_child(&window, &top_app, "https://link.test/", false);
    w.close(&[&opened]);
    assert_eq!(w.active(&window), top_app);
}

#[test]
fn closing_new_tabs_in_turn_walks_back_to_the_top_app() {
    let Setup {
        mut w,
        window,
        top_app,
        ..
    } = top_app_in_front();
    let first = new_tab(&mut w, &window, None);
    let second = new_tab(&mut w, &window, Some("https://second.test/"));
    w.close(&[&second]);
    assert_eq!(w.active(&window), first);
    w.close(&[&first]);
    assert_eq!(w.active(&window), top_app);
}

#[test]
fn a_tab_used_after_the_new_tab_was_opened_comes_back_instead() {
    let Setup {
        mut w,
        window,
        regular,
        ..
    } = top_app_in_front();
    let opened = new_tab(&mut w, &window, None);
    activate(&mut w, &regular);
    activate(&mut w, &opened);
    w.close(&[&opened]);
    assert_eq!(w.active(&window), regular);
}

#[test]
fn a_background_tab_opened_over_a_top_app_keeps_no_way_back() {
    let Setup {
        mut w,
        window,
        top_app,
        ..
    } = top_app_in_front();
    let background = w.open_child(&window, &top_app, "https://later.test/", true);
    assert_eq!(w.state.tabs[&background].close_return_to, None);
}

#[test]
fn a_new_tab_opened_over_a_regular_tab_keeps_no_way_back() {
    let Setup {
        mut w,
        window,
        regular,
        ..
    } = top_app_in_front();
    activate(&mut w, &regular);
    let opened = new_tab(&mut w, &window, None);
    assert_eq!(w.state.tabs[&opened].close_return_to, None);
}

#[test]
fn other_closing_rules_ignore_the_top_app_behind_a_new_tab() {
    for after in [AfterClosingTab::TabAbove, AfterClosingTab::TabBelow] {
        let Setup {
            mut w,
            window,
            regular,
            ..
        } = top_app_in_front();
        w.act(Action::UpdateSettings {
            patch: SettingsPatch::new().set("afterClosingTab", after),
            from_sync: false,
        });
        let opened = new_tab(&mut w, &window, None);
        w.close(&[&opened]);
        assert_eq!(w.active(&window), regular, "{after:?}");
    }
}

#[test]
fn a_closed_top_app_is_not_reopened_by_closing_an_older_tab_opened_over_it() {
    let Setup {
        mut w,
        window,
        top_app,
        regular,
    } = top_app_in_front();
    let older = new_tab(&mut w, &window, Some("https://older.test/"));
    activate(&mut w, &top_app);
    let newer = new_tab(&mut w, &window, None);
    w.close(&[&newer]);
    assert_eq!(w.active(&window), top_app);
    w.close(&[&top_app]);
    let landed = w.active(&window);
    assert_ne!(landed, top_app);
    w.close(&[&landed]);
    assert_ne!(w.active(&window), top_app);
    assert!([older, regular].contains(&landed));
    check_invariants(&w.state);
}

#[test]
fn closing_a_new_tab_beside_a_top_app_and_a_blank_tab_goes_back_to_it() {
    for url in [None, Some("https://typed.test/")] {
        let mut w = World::new();
        let window = w.open();
        let initial = w.order(&window)[0].clone();
        w.act(Action::UpdateSettings {
            patch: SettingsPatch::new().set("afterClosingTab", AfterClosingTab::PreviouslyActive),
            from_sync: false,
        });
        let top_app = w.open_tab(&window, "https://top-app.test/");
        w.act(Action::SetPin {
            tab: top_app.clone(),
            pin: Some(TabPin::TILE),
        });
        w.close(&[&initial]);
        activate(&mut w, &top_app);
        let opened = new_tab(&mut w, &window, url);
        let leaves_empty = w.state.leaves_empty_window(&opened);
        w.act(Action::CloseTabs {
            tabs: vec![opened],
            last_closes_window: !leaves_empty,
        });
        assert_eq!(w.active(&window), top_app, "url={url:?}");
        check_invariants(&w.state);
    }
}

#[test]
fn closing_a_top_app_split_through_its_other_pane_forgets_the_way_back() {
    let Setup {
        mut w,
        window,
        top_app,
        regular,
    } = top_app_in_front();
    let row = w.open_tab(&window, "https://row.test/");
    w.act(Action::SetPin {
        tab: row.clone(),
        pin: Some(TabPin::Row),
    });
    w.act(Action::SplitTabs {
        tabs: vec![top_app.clone(), row.clone()],
        orientation: Orientation::Horizontal,
    });
    activate(&mut w, &top_app);
    let opened = new_tab(&mut w, &window, Some("https://opened.test/"));
    activate(&mut w, &top_app);
    w.close(&[&row]);
    assert_eq!(w.active(&window), opened);
    w.close(&[&opened]);
    assert_eq!(w.active(&window), regular);
    check_invariants(&w.state);
}

#[test]
fn a_shared_top_app_handoff_moves_the_way_back_to_this_windows_copy() {
    let Setup {
        mut w,
        window,
        top_app,
        ..
    } = top_app_in_front();
    let opened = new_tab(&mut w, &window, Some("https://opened.test/"));
    let other = w.open();
    let mirrored = w
        .order(&other)
        .into_iter()
        .find(|id| w.state.tabs[id].pin_key() == w.state.tabs[&top_app].pin_key())
        .expect("the Top App's copy in the other window");
    activate(&mut w, &mirrored);
    activate(&mut w, &opened);
    let local = w
        .order(&window)
        .into_iter()
        .find(|id| w.state.tabs[id].pin_key() == w.state.tabs[&top_app].pin_key())
        .expect("the Top App in this window");
    assert_eq!(w.state.tabs[&opened].close_return_to, Some(local));
}

#[test]
fn a_top_app_pinned_in_another_window_does_not_block_the_way_back() {
    let Setup {
        mut w,
        window,
        top_app,
        ..
    } = top_app_in_front();
    let opened = new_tab(&mut w, &window, Some("https://opened.test/"));
    let other = w.open();
    let elsewhere = w.open_tab(&other, "https://elsewhere.test/");
    w.act(Action::SetPin {
        tab: elsewhere,
        pin: Some(TabPin::TILE),
    });
    activate(&mut w, &opened);
    w.close(&[&opened]);
    assert_eq!(w.active(&window), top_app);
    check_invariants(&w.state);
}

#[test]
fn closing_a_top_app_with_the_tab_opened_over_it_does_not_land_on_the_top_app() {
    for top_app_first in [true, false] {
        let Setup {
            mut w,
            window,
            top_app,
            ..
        } = top_app_in_front();
        let opened = new_tab(&mut w, &window, Some("https://opened.test/"));
        let tabs = if top_app_first {
            vec![top_app.clone(), opened]
        } else {
            vec![opened, top_app.clone()]
        };
        w.act(Action::CloseTabs {
            tabs,
            last_closes_window: false,
        });
        assert_ne!(w.active(&window), top_app, "top_app_first={top_app_first}");
        check_invariants(&w.state);
    }
}

#[test]
fn closing_a_peek_opened_from_a_top_app_and_kept_as_a_tab_goes_back_to_it() {
    let Setup {
        mut w,
        window,
        top_app,
        ..
    } = top_app_in_front();
    w.act(Action::OpenPeek {
        window: window.clone(),
        url: "https://peek.test/".into(),
        source: Some(top_app.clone()),
    });
    w.act(Action::PromotePeek {
        window: window.clone(),
    });
    let kept = w.active(&window);
    assert_ne!(kept, top_app);
    w.close(&[&kept]);
    assert_eq!(w.active(&window), top_app);
    check_invariants(&w.state);
}

#[test]
fn closing_a_new_tab_never_takes_a_top_app_page_frozen_onto_another_window() {
    let Setup {
        mut w,
        window,
        top_app,
        regular,
    } = top_app_in_front();
    let opened = new_tab(&mut w, &window, None);
    let tabs = Arc::make_mut(&mut w.state.tabs);
    Arc::make_mut(tabs.get_mut(&top_app).expect("the Top App"))
        .page
        .kind = PageKind::Frozen {
        holder: regular.clone(),
    };
    w.close(&[&opened]);
    assert_eq!(w.active(&window), regular);
}

fn set_page_kind(w: &mut World, tab: &TabId, kind: PageKind) {
    let tabs = Arc::make_mut(&mut w.state.tabs);
    Arc::make_mut(tabs.get_mut(tab).expect("the tab")).page.kind = kind;
}

#[test]
fn closing_a_new_tab_goes_back_to_a_top_app_still_loading_behind_it() {
    let Setup {
        mut w,
        window,
        top_app,
        ..
    } = top_app_in_front();
    let opened = new_tab(&mut w, &window, None);
    set_page_kind(&mut w, &top_app, PageKind::Idle);
    w.close(&[&opened]);
    assert_eq!(w.active(&window), top_app);
}

#[test]
fn a_frozen_tab_used_later_does_not_block_the_way_back() {
    let Setup {
        mut w,
        window,
        top_app,
        regular,
    } = top_app_in_front();
    let opened = new_tab(&mut w, &window, None);
    let frozen = w.open_tab(&window, "https://frozen.test/");
    activate(&mut w, &opened);
    set_page_kind(&mut w, &frozen, PageKind::Frozen { holder: regular });
    let tabs = Arc::make_mut(&mut w.state.tabs);
    Arc::make_mut(tabs.get_mut(&frozen).expect("the frozen tab")).last_active_at += 1_000_000;
    w.close(&[&opened]);
    assert_eq!(w.active(&window), top_app);
}
