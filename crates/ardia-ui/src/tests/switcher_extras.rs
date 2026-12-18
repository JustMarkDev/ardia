use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{Modifiers, ScrollDelta, ScrollEvent, TestAppContext, TouchPhase, point, px};

use super::support::Browser;
use super::usage_sharing::sharing_on;
use crate::UiHost as _;
use crate::sidebar::tab_switcher;

fn setting(browser: &Browser, cx: &mut TestAppContext, key: &str, value: &str) {
    browser.act(
        cx,
        ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set(key, value),
            from_sync: false,
        },
    );
}

fn tabs(browser: &Browser, cx: &mut TestAppContext, count: usize) -> Vec<ardia_state::TabId> {
    setting(browser, cx, "tabSwitcherOrder", "inOrder");
    setting(browser, cx, "tabSwitcherView", "thumbnails");
    (0..count)
        .map(|i| browser.new_tab(cx, &format!("https://site{i}.example/")))
        .collect()
}

fn show(browser: &Browser, cx: &mut TestAppContext) {
    browser.keys(cx, "ctrl-tab");
    std::thread::sleep(tab_switcher::SHOW_AFTER + Duration::from_millis(20));
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tab-switcher").is_some(),
        "the switcher shows"
    );
}

fn open_now(browser: &Browser) -> Option<tab_switcher::Switcher> {
    tab_switcher::peek(browser.window.as_str())
}

fn step_from_snapshot(browser: &Browser) -> tab_switcher::Step {
    tab_switcher::step(
        &browser.state(),
        browser.window.as_str(),
        false,
        Instant::now(),
    )
}

fn start_switching(browser: &Browser, cx: &mut TestAppContext) {
    browser.update(cx, |view, window, cx| {
        view.handle(crate::msg::Msg::command("tabSwitcher:forward"), window, cx)
    });
    cx.run_until_parked();
}

fn picture() -> Arc<gpui::RenderImage> {
    Arc::new(gpui::RenderImage::new([image::Frame::new(
        image::RgbaImage::new(4, 3),
    )]))
}

#[gpui::test]
fn the_switcher_ignores_empty_cards_hidden_by_the_command_bar(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    setting(&browser, cx, "tabSwitcherOrder", "recent");
    setting(&browser, cx, "tabSwitcherView", "thumbnails");
    setting(&browser, cx, "newTabOpens", "commandBar");
    let empty = browser.new_tab(cx, "");
    browser.act(cx, ardia_state::Action::ActivateTab { tab: first.clone() });
    assert!(
        browser
            .state()
            .hidden_empty_card(&browser.state().tabs[&empty])
    );

    for pin in [None, Some(ardia_state::model::TabPin::Row)] {
        browser.act(
            cx,
            ardia_state::Action::SetPin {
                tab: first.clone(),
                pin,
            },
        );
        assert!(matches!(
            step_from_snapshot(&browser),
            tab_switcher::Step::Nothing
        ));
        assert_eq!(browser.active(), first);
    }

    let plain = browser.new_tab(cx, "https://second.example/");
    assert!(matches!(
        step_from_snapshot(&browser),
        tab_switcher::Step::Opened
    ));
    assert_eq!(
        open_now(&browser).unwrap().ids,
        [plain.clone(), first.clone()]
    );
    tab_switcher::cancel(browser.window.as_str());

    browser.act(
        cx,
        ardia_state::Action::CloseTabs {
            tabs: vec![first.clone()],
            last_closes_window: false,
        },
    );
    assert!(browser.state().tabs[&first].page.is_asleep());
    assert!(matches!(
        step_from_snapshot(&browser),
        tab_switcher::Step::Nothing
    ));
    assert_eq!(browser.active(), plain);
}

#[gpui::test]
fn a_visible_new_tab_page_remains_a_switcher_candidate(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    setting(&browser, cx, "tabSwitcherOrder", "recent");
    setting(&browser, cx, "tabSwitcherView", "thumbnails");
    setting(&browser, cx, "newTabOpens", "page");
    let new_tab = browser.new_tab(cx, "");
    browser.act(cx, ardia_state::Action::ActivateTab { tab: first.clone() });
    assert!(matches!(
        step_from_snapshot(&browser),
        tab_switcher::Step::Opened
    ));
    assert_eq!(open_now(&browser).unwrap().ids, [first, new_tab]);
    tab_switcher::cancel(browser.window.as_str());
}

#[gpui::test]
fn nightly3_one_destination_waits_for_control_up_without_showing_a_panel(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    setting(&browser, cx, "newTabOpens", "commandBar");
    let empty = browser.new_tab(cx, "");
    setting(&browser, cx, "tabSwitcherOrder", "recent");
    for view in ["compactList", "none"] {
        browser.act(cx, ardia_state::Action::ActivateTab { tab: empty.clone() });
        setting(&browser, cx, "tabSwitcherView", view);
        start_switching(&browser, cx);
        assert_eq!(browser.active(), empty);
        let pending = open_now(&browser).expect("a pending switch");
        assert!(!pending.visible(pending.opened + tab_switcher::SHOW_AFTER));
        browser.redraw(cx);
        browser.keys(cx, "escape");
        assert!(!tab_switcher::is_open(browser.window.as_str()));
        assert_eq!(browser.active(), empty);

        start_switching(&browser, cx);
        let mut visual = browser.visual(cx);
        visual.simulate_modifiers_change(gpui::Modifiers::none());
        visual.run_until_parked();
        assert_eq!(browser.active(), first);
    }
}

#[gpui::test]
fn both_switcher_orders_include_restored_and_open_live_tabs_but_skip_sleeping_tabs_and_unloaded_pins(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let restored = browser.new_tab(cx, "https://restored.example/");
    let item = browser.new_tab(cx, "https://item.example/");
    browser.act(
        cx,
        ardia_state::Action::SetTabLiveItem {
            tab: item.clone(),
            live_item: Some(ardia_state::model::LiveItem {
                folder_id: "lf".into(),
                item_id: "1".into(),
                completed: false,
            }),
            home: None,
        },
    );
    setting(&browser, cx, "tabSwitcherView", "thumbnails");
    let unload_and_leave = |browser: &Browser, cx: &mut TestAppContext| {
        browser.act(cx, ardia_state::Action::ActivateTab { tab: first.clone() });
        browser.act(
            cx,
            ardia_state::Action::ForgetPages {
                tabs: vec![restored.clone()],
            },
        );
        assert!(ardia_state::pin_share::is_page_unloaded(
            &browser.state(),
            &restored
        ));
    };
    for order in ["recent", "inOrder"] {
        setting(&browser, cx, "tabSwitcherOrder", order);
        unload_and_leave(&browser, cx);
        browser.keys(cx, "ctrl-tab");
        let ids = open_now(&browser).expect("the switcher opens").ids;
        assert!(ids.contains(&restored) && ids.contains(&item), "{ids:?}");
        let mut visual = browser.visual(cx);
        visual.simulate_modifiers_change(gpui::Modifiers::none());
        visual.run_until_parked();
        let expected = if order == "recent" { &item } else { &restored };
        assert_eq!(&browser.active(), expected, "{order}");
    }
    browser.sleep_tabs(cx, vec![item.clone()]);
    assert!(browser.state().tabs[&item].page.is_asleep());
    browser.act(
        cx,
        ardia_state::Action::SetPin {
            tab: restored.clone(),
            pin: Some(ardia_state::model::TabPin::Row),
        },
    );
    for order in ["recent", "inOrder"] {
        setting(&browser, cx, "tabSwitcherOrder", order);
        unload_and_leave(&browser, cx);
        assert!(matches!(
            step_from_snapshot(&browser),
            tab_switcher::Step::Nothing
        ));
        assert_eq!(browser.active(), first, "{order}");
    }
}

fn wheel(browser: &Browser, cx: &mut TestAppContext, dx: f32, dy: f32) {
    let panel = browser.drawn(cx, "tab-switcher");
    let mut visual = browser.visual(cx);
    visual.simulate_event(ScrollEvent {
        position: panel.center(),
        delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
        modifiers: Modifiers::none(),
        touch_phase: TouchPhase::Moved,
        ..ScrollEvent::default()
    });
    visual.run_until_parked();
    browser.redraw(cx);
}

#[gpui::test]
fn the_wheel_scrolls_an_overflowing_row_and_counts_once(cx: &mut TestAppContext) {
    let sharing = sharing_on("switcher-wheel");
    let browser = Browser::open_on(cx, ardia_state::platform::Platform::Mac);
    tabs(&browser, cx, 14);
    show(&browser, cx);
    let before = open_now(&browser).expect("open").offset;
    let _ = sharing.taken();
    wheel(&browser, cx, -120.0, 0.0);
    let after = open_now(&browser).expect("open").offset;
    assert!(after > before, "{before} -> {after}");
    wheel(&browser, cx, 0.0, -80.0);
    let further = open_now(&browser).expect("open").offset;
    assert!(
        further > after,
        "a plain mouse wheel moves the row too: {after} -> {further}"
    );
    assert_eq!(sharing.take_one("tab_switcher_wheel_scrolls"), 1);
    browser.redraw(cx);
    assert_eq!(
        open_now(&browser).expect("open").offset,
        further,
        "a redraw keeps the wheel's place"
    );
}

#[gpui::test]
fn a_switcher_that_fits_does_not_scroll(cx: &mut TestAppContext) {
    let sharing = sharing_on("switcher-wheel-fits");
    let browser = Browser::open_on(cx, ardia_state::platform::Platform::Mac);
    tabs(&browser, cx, 2);
    show(&browser, cx);
    let _ = sharing.taken();
    wheel(&browser, cx, -120.0, 0.0);
    assert_eq!(open_now(&browser).expect("open").offset, 0.0);
    assert_eq!(sharing.take_one("tab_switcher_wheel_scrolls"), 0);
}

#[gpui::test]
fn the_close_key_closes_the_focused_row_not_the_active_tab(cx: &mut TestAppContext) {
    let sharing = sharing_on("switcher-close-row");
    let browser = Browser::open_on(cx, ardia_state::platform::Platform::Mac);
    tabs(&browser, cx, 3);
    let active = browser.active();
    show(&browser, cx);
    let focused = {
        let open = open_now(&browser).expect("open");
        open.ids[open.index].clone()
    };
    assert_ne!(focused, active);
    let count = browser.tab_count();
    let _ = sharing.taken();
    browser.keys(cx, "cmd-w");
    browser.redraw(cx);
    assert_eq!(browser.tab_count(), count - 1);
    assert!(
        browser.state().tab(focused.as_str()).is_none(),
        "the focused row closed"
    );
    assert_eq!(browser.active(), active, "the active tab stays");
    assert!(
        tab_switcher::is_open(browser.window.as_str()),
        "the switcher stays up"
    );
    assert_eq!(sharing.take_one("tab_switcher_row_closes"), 1);

    browser.keys(cx, "cmd-w");
    assert_eq!(
        browser.tab_count(),
        count - 1,
        "a held key closes no second row"
    );
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("cmd-w").expect("a key"),
    });
    visual.run_until_parked();
    browser.keys(cx, "ctrl-w");
    browser.redraw(cx);
    assert_eq!(
        browser.tab_count(),
        count - 2,
        "a fresh press closes the next one"
    );
    assert_eq!(sharing.take_one("tab_switcher_row_closes"), 1);
}

#[gpui::test]
fn letting_go_of_the_keys_under_a_menu_commits_when_the_menu_closes(cx: &mut TestAppContext) {
    let sharing = sharing_on("switcher-menu-release");
    let browser = Browser::open_on(cx, ardia_state::platform::Platform::Mac);
    tabs(&browser, cx, 2);
    let active = browser.active();
    show(&browser, cx);
    let _ = sharing.taken();
    browser.host.close_menu(false);
    cx.run_until_parked();
    assert!(
        tab_switcher::is_open(browser.window.as_str()),
        "keys still held: it stays"
    );
    browser.host.close_menu(true);
    cx.run_until_parked();
    assert!(!tab_switcher::is_open(browser.window.as_str()));
    assert_ne!(browser.active(), active, "the focused tab was picked");
    assert_eq!(sharing.take_one("tab_switcher_menu_releases"), 1);
}

#[gpui::test]
fn a_switcher_opened_with_no_keys_held_switches_at_once(cx: &mut TestAppContext) {
    let sharing = sharing_on("switcher-no-keys");
    let browser = Browser::open(cx);
    tabs(&browser, cx, 2);
    let active = browser.active();
    browser.host.close_menu(true);
    cx.run_until_parked();
    let _ = sharing.taken();
    browser.update(cx, |view, window, cx| {
        view.run_command("tabSwitcher", window, cx)
    });
    cx.run_until_parked();
    assert!(!tab_switcher::is_open(browser.window.as_str()));
    assert_ne!(browser.active(), active);
    assert_eq!(sharing.take_one("tab_switcher_menu_releases"), 0);
}

#[gpui::test]
fn cards_show_page_pictures_and_count_ones_that_come_late(cx: &mut TestAppContext) {
    cx.update(|cx| crate::platform::set(ardia_state::platform::Platform::Mac, cx));
    let sharing = sharing_on("switcher-pictures");
    let browser = Browser::open(cx);
    let opened = tabs(&browser, cx, 3);
    browser.host.set_tab_picture(&opened[0], picture());
    cx.run_until_parked();
    show(&browser, cx);
    assert!(
        browser
            .host
            .remembered_pictures()
            .contains(&browser.active()),
        "opening the switcher takes the current page's picture"
    );
    let _ = sharing.taken();
    browser.redraw(cx);
    assert_eq!(sharing.take_one("tab_switcher_pictures_late"), 0);
    browser.host.set_tab_picture(&opened[1], picture());
    cx.run_until_parked();
    browser.redraw(cx);
    assert_eq!(sharing.take_one("tab_switcher_pictures_late"), 1);
    browser.host.set_tab_picture(&opened[1], picture());
    cx.run_until_parked();
    browser.redraw(cx);
    assert_eq!(
        sharing.take_one("tab_switcher_pictures_late"),
        0,
        "once per card"
    );
}

fn in_atlas(browser: &Browser, cx: &mut TestAppContext, image: &gpui::RenderImage) -> bool {
    browser.update(cx, |_, window, _| window.has_image_atlas_entry(image))
}

#[gpui::test]
fn a_replaced_or_closed_cards_picture_leaves_the_atlas(cx: &mut TestAppContext) {
    cx.update(|cx| crate::platform::set(ardia_state::platform::Platform::Mac, cx));
    let browser = Browser::open(cx);
    let opened = tabs(&browser, cx, 3);
    let first = picture();
    browser.host.set_tab_picture(&opened[0], Arc::clone(&first));
    cx.run_until_parked();
    show(&browser, cx);
    assert!(
        in_atlas(&browser, cx, &first),
        "the card painted its picture"
    );

    let second = picture();
    browser
        .host
        .set_tab_picture(&opened[0], Arc::clone(&second));
    cx.run_until_parked();
    browser.redraw(cx);
    assert!(in_atlas(&browser, cx, &second));
    assert!(
        !in_atlas(&browser, cx, &first),
        "a replaced picture is dropped from the atlas"
    );

    browser.act(
        cx,
        ardia_state::Action::CloseTabs {
            tabs: vec![opened[0].clone()],
            last_closes_window: false,
        },
    );
    browser.redraw(cx);
    assert!(browser.state().tab(opened[0].as_str()).is_none());
    assert!(
        !in_atlas(&browser, cx, &second),
        "a closed tab's picture is dropped from the atlas"
    );
}

#[gpui::test]
fn a_picture_retired_after_the_switcher_closes_still_leaves_the_atlas(cx: &mut TestAppContext) {
    cx.update(|cx| crate::platform::set(ardia_state::platform::Platform::Mac, cx));
    let browser = Browser::open(cx);
    let opened = tabs(&browser, cx, 3);
    let painted = picture();
    browser
        .host
        .set_tab_picture(&opened[0], Arc::clone(&painted));
    cx.run_until_parked();
    show(&browser, cx);
    assert!(in_atlas(&browser, cx, &painted));
    browser.keys(cx, "escape");
    cx.run_until_parked();
    assert!(open_now(&browser).is_none(), "the switcher is closed");

    browser.host.set_tab_picture(&opened[0], picture());
    cx.run_until_parked();
    assert!(
        !in_atlas(&browser, cx, &painted),
        "a picture retired while the switcher is closed is dropped without waiting for it to reopen"
    );
}

#[gpui::test]
fn only_the_shown_cards_and_a_few_beside_them_ask_for_pictures(cx: &mut TestAppContext) {
    cx.update(|cx| crate::platform::set(ardia_state::platform::Platform::Mac, cx));
    let browser = Browser::open(cx);
    tabs(&browser, cx, 15);
    show(&browser, cx);
    let open = tab_switcher::peek(browser.window.as_str()).expect("the switcher is open");
    assert!(open.ids.len() > tab_switcher::MAX_CARDS + 2 * tab_switcher::PICTURE_LOOK_AHEAD);
    let wanted: std::collections::HashSet<_> = browser.host.wanted_pictures().into_iter().collect();
    let asked: Vec<usize> = open
        .ids
        .iter()
        .enumerate()
        .filter(|(_, id)| wanted.contains(*id))
        .map(|(i, _)| i)
        .collect();
    assert!(asked.contains(&open.index), "the focused card asks");
    let (first, last) = (asked[0], asked[asked.len() - 1]);
    assert_eq!(
        asked.len(),
        last - first + 1,
        "the asked cards sit together"
    );
    assert!(
        asked.len() <= tab_switcher::MAX_CARDS + 2 * tab_switcher::PICTURE_LOOK_AHEAD,
        "{} of {} cards asked for pictures",
        asked.len(),
        open.ids.len()
    );
}

#[gpui::test]
fn a_tab_kept_in_front_for_a_moment_gets_its_picture_taken(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://settled.example/");
    browser.redraw(cx);
    assert!(!browser.host.remembered_pictures().contains(&tab));
    cx.executor()
        .advance_clock(tab_switcher::PICTURE_SETTLE + Duration::from_millis(50));
    cx.run_until_parked();
    assert!(browser.host.remembered_pictures().contains(&tab));
}

#[gpui::test]
fn non_thumbnail_views_cancel_pending_pictures_and_skip_new_pages(cx: &mut TestAppContext) {
    for view in ["compactList", "none"] {
        let browser = Browser::open(cx);
        browser.new_tab(cx, "https://pending.example/");
        setting(&browser, cx, "tabSwitcherView", view);
        cx.executor().advance_clock(tab_switcher::PICTURE_SETTLE);
        cx.run_until_parked();
        assert!(browser.host.remembered_pictures().is_empty(), "{view}");

        browser.new_tab(cx, "https://disabled.example/");
        cx.executor().advance_clock(tab_switcher::PICTURE_SETTLE);
        cx.run_until_parked();
        assert!(browser.host.remembered_pictures().is_empty(), "{view}");
    }
}

#[gpui::test]
fn reenabling_thumbnails_restarts_the_settle_delay_for_the_same_page(cx: &mut TestAppContext) {
    for view in ["compactList", "none"] {
        let browser = switching(cx, "recent", view);
        let tab = browser.active();
        setting(&browser, cx, "tabSwitcherView", "thumbnails");
        let half = tab_switcher::PICTURE_SETTLE / 2;
        cx.executor().advance_clock(half);
        cx.run_until_parked();
        setting(&browser, cx, "tabSwitcherView", view);
        setting(&browser, cx, "tabSwitcherView", "thumbnails");

        cx.executor().advance_clock(half);
        cx.run_until_parked();
        assert!(browser.host.remembered_pictures().is_empty(), "{view}");
        cx.executor().advance_clock(half);
        cx.run_until_parked();
        assert_eq!(browser.host.remembered_pictures(), [tab], "{view}");
    }
}

#[gpui::test]
fn the_arrow_keys_move_the_focus_like_the_old_switcher(cx: &mut TestAppContext) {
    cx.update(|cx| crate::platform::set(ardia_state::platform::Platform::Mac, cx));
    let browser = Browser::open(cx);
    tabs(&browser, cx, 3);
    show(&browser, cx);
    let start = open_now(&browser).expect("open").index;
    let count = open_now(&browser).expect("open").ids.len();
    browser.keys(cx, "right");
    assert_eq!(open_now(&browser).expect("open").index, (start + 1) % count);
    browser.keys(cx, "left");
    browser.keys(cx, "left");
    assert_eq!(
        open_now(&browser).expect("open").index,
        (start + count - 1) % count
    );
    assert!(
        tab_switcher::is_open(browser.window.as_str()),
        "arrows don't commit"
    );
}

fn loading(browser: &Browser, cx: &mut TestAppContext, tab: &ardia_state::TabId, on: bool) {
    browser.act(
        cx,
        ardia_state::Action::UpdatePage {
            tab: tab.clone(),
            update: ardia_state::actions::PageUpdate {
                loading: Some(on),
                ..Default::default()
            },
        },
    );
    browser.redraw(cx);
}

#[gpui::test]
fn a_loading_page_gets_its_picture_once_it_has_loaded(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://slow.example/");
    loading(&browser, cx, &tab, true);
    cx.executor()
        .advance_clock(tab_switcher::PICTURE_SETTLE + Duration::from_millis(50));
    cx.run_until_parked();
    assert!(
        !browser.host.remembered_pictures().contains(&tab),
        "no picture while it loads"
    );
    loading(&browser, cx, &tab, false);
    cx.executor()
        .advance_clock(tab_switcher::PICTURE_SETTLE + Duration::from_millis(50));
    cx.run_until_parked();
    assert!(browser.host.remembered_pictures().contains(&tab));
}

fn switch_once(
    browser: &Browser,
    cx: &mut TestAppContext,
    keys: &str,
) -> Option<Vec<ardia_state::TabId>> {
    browser.keys(cx, keys);
    let listed = open_now(browser).map(|open| open.ids);
    if listed.is_some() {
        browser.keys(cx, "enter");
    }
    browser.redraw(cx);
    assert!(open_now(browser).is_none(), "the switch lands");
    listed
}

fn ctrl_tab_once(browser: &Browser, cx: &mut TestAppContext) -> Option<Vec<ardia_state::TabId>> {
    switch_once(browser, cx, "ctrl-tab")
}

struct Clock(std::cell::Cell<ardia_state::Millis>);

impl Clock {
    fn new() -> Self {
        Clock(std::cell::Cell::new(
            ardia_state::store::now_ms() + 60 * 60 * 1000,
        ))
    }

    fn focus(&self, browser: &Browser, cx: &mut TestAppContext, tab: &ardia_state::TabId) {
        self.0.set(self.0.get() + 1000);
        browser
            .host
            .store()
            .dispatch_at(
                ardia_state::Action::ActivateTab { tab: tab.clone() },
                self.0.get(),
            )
            .expect("the tab shows");
        cx.run_until_parked();
        browser.redraw(cx);
    }
}

fn split_of(browser: &Browser, cx: &mut TestAppContext, panes: &[&ardia_state::TabId]) {
    browser.act(
        cx,
        ardia_state::Action::SplitTabs {
            tabs: panes.iter().map(|pane| (*pane).clone()).collect(),
            orientation: ardia_state::model::Orientation::Horizontal,
        },
    );
    browser.redraw(cx);
}

fn switching(cx: &mut TestAppContext, order: &str, view: &str) -> Browser {
    let browser = Browser::open(cx);
    setting(&browser, cx, "tabSwitcherOrder", order);
    setting(&browser, cx, "tabSwitcherView", view);
    browser
}

#[gpui::test]
fn ctrl_tab_leaves_a_split_instead_of_flipping_to_its_other_pane(cx: &mut TestAppContext) {
    for (order, view) in [
        ("recent", "thumbnails"),
        ("recent", "compactList"),
        ("recent", "none"),
        ("inOrder", "thumbnails"),
        ("inOrder", "none"),
    ] {
        let browser = switching(cx, order, view);
        let clock = Clock::new();
        let outside = browser.active();
        let left = browser.new_tab(cx, "https://left.example/");
        let right = browser.new_tab(cx, "https://right.example/");
        split_of(&browser, cx, &[&left, &right]);
        let mode = format!("{order}/{view}");
        for (pane, other) in [(&left, &right), (&right, &left)] {
            clock.focus(&browser, cx, &outside);
            clock.focus(&browser, cx, other);
            clock.focus(&browser, cx, pane);
            let listed = ctrl_tab_once(&browser, cx);
            assert_eq!(
                browser.active(),
                outside,
                "{mode}: ⌃Tab from a pane leaves the split rather than flipping to its sibling"
            );
            if let Some(listed) = listed {
                assert_eq!(listed.len(), 2, "{mode}: the split is one entry");
                assert!(listed.contains(pane) && !listed.contains(other), "{mode}");
            }
            ctrl_tab_once(&browser, cx);
            assert_eq!(
                &browser.active(),
                pane,
                "{mode}: going back to the split focuses the pane it had"
            );
        }
    }
}

#[gpui::test]
fn shift_ctrl_tab_leaves_a_split_backwards_too(cx: &mut TestAppContext) {
    for order in ["recent", "inOrder"] {
        let browser = switching(cx, order, "thumbnails");
        let clock = Clock::new();
        let first = browser.active();
        let left = browser.new_tab(cx, "https://left.example/");
        let right = browser.new_tab(cx, "https://right.example/");
        let last = browser.new_tab(cx, "https://last.example/");
        split_of(&browser, cx, &[&left, &right]);
        for tab in [&left, &last, &first, &right] {
            clock.focus(&browser, cx, tab);
        }
        let listed = switch_once(&browser, cx, "ctrl-shift-tab").expect("the switcher opens");
        assert_eq!(listed.len(), 3, "{order}: the split is one entry");
        let expected = if order == "recent" { &last } else { &first };
        assert_eq!(
            &browser.active(),
            expected,
            "{order}: ⇧⌃Tab from a pane steps back past the split, not to its sibling"
        );
    }
}

#[gpui::test]
fn a_reverse_step_while_control_is_held_keeps_one_mru_switcher(cx: &mut TestAppContext) {
    use ardia_state::model::TabLayout;

    for layout in [TabLayout::Sidebar, TabLayout::Top] {
        let browser = switching(cx, "recent", "thumbnails");
        browser.act(
            cx,
            ardia_state::Action::SetTabLayout {
                window: Some(browser.window.clone()),
                layout,
            },
        );
        assert_eq!(browser.state().tab_layout(browser.window.as_str()), layout);
        let initial = browser.active();
        let first = browser.new_tab(cx, "https://first.example/");
        let middle = browser.new_tab(cx, "https://middle.example/");
        let last = browser.new_tab(cx, "https://last.example/");
        let clock = Clock::new();
        for tab in [&last, &initial, &first, &middle] {
            clock.focus(&browser, cx, tab);
        }

        let mods = |cx: &mut TestAppContext, modifiers| {
            let mut visual = browser.visual(cx);
            visual.simulate_modifiers_change(modifiers);
            visual.run_until_parked();
        };
        let selected = || {
            let open = open_now(&browser).expect("the visual switcher stays open");
            open.ids[open.index].clone()
        };
        let control = Modifiers::control();
        let control_shift = Modifiers {
            shift: true,
            ..control
        };
        mods(cx, control);
        browser.keys(cx, "ctrl-tab");
        assert_eq!(selected(), first);
        mods(cx, control_shift);
        browser.keys(cx, "ctrl-shift-tab");
        assert_eq!(selected(), middle);
        browser.keys(cx, "ctrl-shift-tab");
        assert_eq!(selected(), last);
        assert_eq!(browser.active(), middle);
        mods(cx, control);
        assert_eq!(selected(), last);
        mods(cx, Modifiers::none());
        assert!(open_now(&browser).is_none());
        assert_eq!(browser.active(), last);
    }
}

#[gpui::test]
fn ctrl_tab_treats_a_three_pane_split_and_a_second_split_as_one_entry_each(
    cx: &mut TestAppContext,
) {
    for order in ["recent", "inOrder"] {
        let browser = switching(cx, order, "thumbnails");
        let clock = Clock::new();
        let outside = browser.active();
        let a = browser.new_tab(cx, "https://a.example/");
        let b = browser.new_tab(cx, "https://b.example/");
        let c = browser.new_tab(cx, "https://c.example/");
        let d = browser.new_tab(cx, "https://d.example/");
        let e = browser.new_tab(cx, "https://e.example/");
        split_of(&browser, cx, &[&a, &b, &c]);
        split_of(&browser, cx, &[&d, &e]);
        for tab in [&outside, &e, &d, &a, &c, &b] {
            clock.focus(&browser, cx, tab);
        }
        let listed = ctrl_tab_once(&browser, cx).expect("the switcher opens");
        assert_eq!(listed.len(), 3, "{order}: {listed:?}");
        assert!(listed.contains(&b) && listed.contains(&d), "{order}");
        assert_eq!(
            browser.active(),
            d,
            "{order}: the next split, on its last pane"
        );
        ctrl_tab_once(&browser, cx);
        if order == "inOrder" {
            assert_eq!(browser.active(), outside, "{order}");
            ctrl_tab_once(&browser, cx);
        }
        assert_eq!(
            browser.active(),
            b,
            "{order}: the three-pane split comes back on the pane it had"
        );
    }
}

#[gpui::test]
fn closing_the_pane_a_split_entry_shows_keeps_the_split_in_the_open_switcher(
    cx: &mut TestAppContext,
) {
    for panes in [2usize, 3] {
        let browser = switching(cx, "recent", "thumbnails");
        let clock = Clock::new();
        let outside = browser.active();
        let tabs: Vec<ardia_state::TabId> = (0..panes)
            .map(|i| browser.new_tab(cx, &format!("https://pane{i}.example/")))
            .collect();
        let refs: Vec<&ardia_state::TabId> = tabs.iter().collect();
        split_of(&browser, cx, &refs);
        for tab in tabs.iter().chain([&outside]) {
            clock.focus(&browser, cx, tab);
        }
        let shown = tabs.last().expect("a pane").clone();
        let survivor = tabs[panes - 2].clone();
        browser.keys(cx, "ctrl-tab");
        let open = open_now(&browser).expect("the switcher opens");
        assert_eq!(open.ids, [outside.clone(), shown.clone()], "{panes} panes");
        assert_eq!(open.index, 1);
        browser.act(
            cx,
            ardia_state::Action::CloseTabs {
                tabs: vec![shown],
                last_closes_window: false,
            },
        );
        browser.redraw(cx);
        let open = open_now(&browser).expect("the switcher stays open");
        assert_eq!(
            open.ids,
            [outside, survivor.clone()],
            "{panes} panes: a surviving pane takes the closed pane's place"
        );
        assert_eq!(open.index, 1, "{panes} panes: the pick stays on the split");
        browser.keys(cx, "enter");
        browser.redraw(cx);
        assert_eq!(browser.active(), survivor, "{panes} panes");
    }
}

#[gpui::test]
fn a_pane_taken_out_of_the_split_never_takes_the_split_entry_back(cx: &mut TestAppContext) {
    let browser = switching(cx, "recent", "thumbnails");
    let clock = Clock::new();
    let outside = browser.active();
    let tabs: Vec<ardia_state::TabId> = (0..4)
        .map(|i| browser.new_tab(cx, &format!("https://pane{i}.example/")))
        .collect();
    let (stays, moved, shown, other) = (&tabs[0], &tabs[1], &tabs[2], &tabs[3]);
    split_of(&browser, cx, &[stays, moved, shown]);
    for tab in [other, stays, moved, shown, &outside] {
        clock.focus(&browser, cx, tab);
    }
    browser.keys(cx, "ctrl-tab");
    assert_eq!(
        open_now(&browser).expect("the switcher opens").ids,
        [outside.clone(), shown.clone(), other.clone()]
    );
    split_of(&browser, cx, &[moved, other]);
    browser.act(
        cx,
        ardia_state::Action::CloseTabs {
            tabs: vec![shown.clone()],
            last_closes_window: false,
        },
    );
    browser.redraw(cx);
    let open = open_now(&browser).expect("the switcher stays open");
    assert_eq!(
        open.ids,
        [outside, stays.clone(), other.clone()],
        "the pane left behind takes the entry, not the one moved into another split"
    );
    assert_eq!(open.index, 1);
}

#[gpui::test]
fn a_split_that_gains_a_pane_while_the_switcher_is_open_keeps_its_entry(cx: &mut TestAppContext) {
    let browser = switching(cx, "recent", "thumbnails");
    let clock = Clock::new();
    let outside = browser.active();
    let a = browser.new_tab(cx, "https://a.example/");
    let b = browser.new_tab(cx, "https://b.example/");
    let joins = browser.new_tab(cx, "https://joins.example/");
    split_of(&browser, cx, &[&a, &b]);
    for tab in [&joins, &a, &b, &outside] {
        clock.focus(&browser, cx, tab);
    }
    browser.keys(cx, "ctrl-tab");
    assert_eq!(
        open_now(&browser).expect("the switcher opens").ids,
        [outside.clone(), b.clone(), joins.clone()]
    );
    browser.act(
        cx,
        ardia_state::Action::DropIntoSplit {
            tab: joins.clone(),
            anchor: b.clone(),
            side: ardia_state::splits::SplitSide::Right,
        },
    );
    assert_eq!(
        browser.state().split_of(b.as_str()).map(|s| s.pane_count()),
        Some(3)
    );
    browser.act(
        cx,
        ardia_state::Action::CloseTabs {
            tabs: vec![b.clone()],
            last_closes_window: false,
        },
    );
    browser.redraw(cx);
    let open = open_now(&browser).expect("the switcher stays open");
    assert_eq!(
        open.ids,
        [outside, a.clone()],
        "the grown split keeps one entry, on a pane still in it"
    );
    assert_eq!(open.index, 1);
}

#[gpui::test]
fn a_listed_tab_joining_a_split_while_the_switcher_is_open_leaves_one_entry(
    cx: &mut TestAppContext,
) {
    for (picked, lands) in [(1usize, 1usize), (2, 1), (3, 2)] {
        let browser = switching(cx, "recent", "thumbnails");
        let clock = Clock::new();
        let outside = browser.active();
        let a = browser.new_tab(cx, "https://a.example/");
        let b = browser.new_tab(cx, "https://b.example/");
        let joins = browser.new_tab(cx, "https://joins.example/");
        let after = browser.new_tab(cx, "https://after.example/");
        split_of(&browser, cx, &[&a, &b]);
        for tab in [&after, &joins, &a, &b, &outside] {
            clock.focus(&browser, cx, tab);
        }
        browser.keys(cx, "ctrl-tab");
        assert_eq!(
            open_now(&browser).expect("the switcher opens").ids,
            [outside.clone(), b.clone(), joins.clone(), after.clone()]
        );
        tab_switcher::move_focus(browser.window.as_str(), picked as i32 - 1);
        browser.act(
            cx,
            ardia_state::Action::DropIntoSplit {
                tab: joins.clone(),
                anchor: b.clone(),
                side: ardia_state::splits::SplitSide::Right,
            },
        );
        browser.redraw(cx);
        let open = open_now(&browser).expect("the switcher stays open");
        assert_eq!(
            open.ids,
            [outside.clone(), b.clone(), after.clone()],
            "pick {picked}: the split that took a listed tab is one entry"
        );
        assert_eq!(
            open.index, lands,
            "pick {picked}: the pick follows its row past the removed one"
        );
        assert_eq!(
            open.split_entries.get(&b).map(|entry| entry.panes.len()),
            Some(3),
            "pick {picked}: the entry knows the grown split"
        );
        let expected = open.ids[lands].clone();
        browser.keys(cx, "enter");
        browser.redraw(cx);
        assert_eq!(browser.active(), expected, "pick {picked}");
    }
}

#[gpui::test]
fn a_listed_tab_split_with_a_new_tab_while_the_switcher_is_open_hands_its_entry_on(
    cx: &mut TestAppContext,
) {
    let browser = switching(cx, "recent", "thumbnails");
    let clock = Clock::new();
    let outside = browser.active();
    let listed = browser.new_tab(cx, "https://listed.example/");
    for tab in [&listed, &outside] {
        clock.focus(&browser, cx, tab);
    }
    browser.keys(cx, "ctrl-tab");
    assert_eq!(
        open_now(&browser).expect("the switcher opens").ids,
        [outside.clone(), listed.clone()]
    );
    let fresh = browser
        .host
        .store()
        .dispatch(ardia_state::Action::NewTab {
            window: browser.window.clone(),
            tab: ardia_state::actions::NewTab {
                url: Some("https://fresh.example/".into()),
                background: true,
                ..ardia_state::actions::NewTab::default()
            },
        })
        .expect("a tab")
        .tab
        .expect("the new tab");
    split_of(&browser, cx, &[&listed, &fresh]);
    assert!(open_now(&browser).is_some(), "the switcher stays open");
    browser.act(
        cx,
        ardia_state::Action::CloseTabs {
            tabs: vec![listed.clone()],
            last_closes_window: false,
        },
    );
    browser.redraw(cx);
    let open = open_now(&browser).expect("the switcher stays open");
    assert_eq!(
        open.ids,
        [outside, fresh.clone()],
        "the new pane takes the closed pane's row"
    );
    assert_eq!(open.index, 1);
}

fn close_a_pinned_pane(
    cx: &mut TestAppContext,
    from_switcher: bool,
) -> Vec<Option<(bool, Option<usize>)>> {
    cx.update(|cx| crate::platform::set(ardia_state::platform::Platform::Mac, cx));
    let browser = switching(cx, "recent", "thumbnails");
    let clock = Clock::new();
    let outside = browser.active();
    let first = browser.new_tab(cx, "https://first.example/");
    let second = browser.new_tab(cx, "https://second.example/");
    let loose = browser.new_tab(cx, "https://loose.example/");
    browser.act(
        cx,
        ardia_state::Action::PinTabs {
            tabs: vec![first.clone(), second.clone()],
            pin: Some(ardia_state::model::TabPin::Row),
        },
    );
    split_of(&browser, cx, &[&first, &second, &loose]);
    assert_eq!(
        browser
            .state()
            .split_of(first.as_str())
            .map(|s| s.pane_count()),
        Some(3),
        "two pinned panes and a loose one share the split"
    );
    for tab in [&loose, &second, &first, &outside] {
        clock.focus(&browser, cx, tab);
    }
    if from_switcher {
        show(&browser, cx);
        let open = open_now(&browser).expect("the switcher is open");
        assert_eq!(open.ids[open.index], first, "the split's entry is picked");
        browser.keys(cx, "cmd-w");
        browser.redraw(cx);
        tab_switcher::cancel(browser.window.as_str());
    } else {
        browser.update(cx, |view, window, cx| {
            view.handle(crate::msg::Msg::PressTabClose(first.clone()), window, cx)
        });
        cx.run_until_parked();
    }
    let state = browser.state();
    [&first, &second, &loose]
        .into_iter()
        .map(|tab| {
            state.tab(tab.as_str()).map(|t| {
                (
                    t.page.is_asleep(),
                    state.split_of(tab.as_str()).map(|s| s.pane_count()),
                )
            })
        })
        .collect()
}

#[gpui::test]
fn closing_a_pinned_pane_from_the_switcher_matches_closing_it_from_the_sidebar(
    cx: &mut TestAppContext,
) {
    let from_sidebar = close_a_pinned_pane(cx, false);
    let from_switcher = close_a_pinned_pane(cx, true);
    assert_eq!(from_switcher, from_sidebar);
}

#[gpui::test]
fn ctrl_tab_still_steps_through_tabs_that_are_not_split(cx: &mut TestAppContext) {
    for order in ["recent", "inOrder"] {
        let browser = switching(cx, order, "thumbnails");
        let clock = Clock::new();
        let first = browser.active();
        let second = browser.new_tab(cx, "https://second.example/");
        let third = browser.new_tab(cx, "https://third.example/");
        clock.focus(&browser, cx, &first);
        clock.focus(&browser, cx, &second);
        clock.focus(&browser, cx, &third);
        let listed = ctrl_tab_once(&browser, cx).expect("the switcher opens");
        assert_eq!(listed.len(), 3, "{order}");
        let expected = if order == "recent" { &second } else { &first };
        assert_eq!(&browser.active(), expected, "{order}");
    }
}

fn drawn(
    browser: &Browser,
    cx: &mut TestAppContext,
    prefix: &str,
    tab: &ardia_state::TabId,
) -> Option<gpui::Bounds<gpui::Pixels>> {
    browser.bounds(cx, Box::leak(format!("{prefix}:{tab}").into_boxed_str()))
}

fn inside(outer: gpui::Bounds<gpui::Pixels>, inner: gpui::Bounds<gpui::Pixels>) -> bool {
    inner.left() >= outer.left()
        && inner.right() <= outer.right()
        && inner.top() >= outer.top()
        && inner.bottom() <= outer.bottom()
}

fn side_by_side(parts: &[gpui::Bounds<gpui::Pixels>]) -> bool {
    parts
        .windows(2)
        .all(|pair| pair[0].right() <= pair[1].left())
}

#[gpui::test]
fn a_split_draws_as_one_switcher_entry_showing_every_pane(cx: &mut TestAppContext) {
    for (view, entry_kind) in [
        ("thumbnails", "switcher-card"),
        ("compactList", "switcher-row"),
    ] {
        for count in [2usize, 3] {
            let mode = format!("{view}, {count} panes");
            let browser = switching(cx, "recent", view);
            let clock = Clock::new();
            let outside = browser.active();
            let panes: Vec<ardia_state::TabId> = (0..count)
                .map(|i| browser.new_tab(cx, &format!("https://pane{i}.example/")))
                .collect();
            let refs: Vec<&ardia_state::TabId> = panes.iter().collect();
            split_of(&browser, cx, &refs);
            for tab in panes.iter().chain([&outside]) {
                clock.focus(&browser, cx, tab);
                browser.host.set_tab_picture(tab, picture());
            }
            show(&browser, cx);
            let open = open_now(&browser).expect("the switcher is open");
            let entry = panes.last().expect("a pane");
            assert_eq!(open.ids, [outside.clone(), entry.clone()], "{mode}");
            let shown = drawn(&browser, cx, entry_kind, entry).expect("the split's entry draws");
            for other in &panes[..count - 1] {
                assert!(
                    drawn(&browser, cx, entry_kind, other).is_none(),
                    "{mode}: no second entry for a pane of the same split"
                );
            }
            let labels: Vec<_> = panes
                .iter()
                .map(|pane| {
                    drawn(&browser, cx, "switcher-pane-label", pane)
                        .unwrap_or_else(|| panic!("{mode}: every pane's title is in the entry"))
                })
                .collect();
            assert!(labels.iter().all(|label| inside(shown, *label)), "{mode}");
            assert!(side_by_side(&labels), "{mode}: titles sit in split order");
            let lone = drawn(&browser, cx, entry_kind, &outside).expect("the plain tab's entry");
            let lone_label = drawn(&browser, cx, "switcher-pane-label", &outside)
                .expect("the plain tab's title");
            assert!(inside(lone, lone_label), "{mode}");
            assert!(
                drawn(&browser, cx, "switcher-pane", &outside).is_none(),
                "{mode}"
            );
            if view == "thumbnails" {
                let shots: Vec<_> = panes
                    .iter()
                    .map(|pane| {
                        drawn(&browser, cx, "switcher-pane", pane)
                            .unwrap_or_else(|| panic!("{mode}: every pane has a preview"))
                    })
                    .collect();
                assert!(shots.iter().all(|shot| inside(shown, *shot)), "{mode}");
                assert!(side_by_side(&shots), "{mode}: previews sit in split order");
                let wanted: std::collections::HashSet<_> =
                    browser.host.wanted_pictures().into_iter().collect();
                assert!(
                    panes.iter().all(|pane| wanted.contains(pane)),
                    "{mode}: every pane's picture is asked for"
                );
            }
            browser.keys(cx, "enter");
            browser.redraw(cx);
            assert_eq!(
                &browser.active(),
                entry,
                "{mode}: picking the combined entry restores the split on its last pane"
            );
        }
    }
}

struct AcrossProfiles {
    browser: Browser,
    home: ardia_state::TabId,
    earlier: ardia_state::TabId,
    work: ardia_state::TabId,
}

fn across_profiles(cx: &mut TestAppContext, view: &str) -> AcrossProfiles {
    cx.update(|cx| crate::platform::set(ardia_state::platform::Platform::Mac, cx));
    let browser = switching(cx, "recent", view);
    let clock = Clock::new();
    let home_profile = browser.profile();
    let earlier = browser.active();
    let home = browser.new_tab(cx, "https://home.example/");
    browser.create_profile(cx, "Work", None);
    let work_profile = browser
        .state()
        .profile_order
        .last()
        .cloned()
        .expect("the new profile");
    browser.switch_profile(cx, &work_profile);
    let work = browser.new_tab(cx, "https://work.example/");
    browser.switch_profile(cx, &home_profile);
    for tab in [&earlier, &work, &home] {
        clock.focus(&browser, cx, tab);
    }
    AcrossProfiles {
        browser,
        home,
        earlier,
        work,
    }
}

#[gpui::test]
fn deck_names_the_profile_of_each_card_once_tabs_come_from_every_profile(cx: &mut TestAppContext) {
    let sharing = sharing_on("switcher-across-profiles");
    let AcrossProfiles {
        browser,
        home,
        earlier,
        work,
    } = across_profiles(cx, "thumbnails");
    show(&browser, cx);
    for tab in [&home, &earlier] {
        assert!(drawn(&browser, cx, "switcher-profile-badge", tab).is_none());
    }
    assert!(browser.bounds(cx, "switcher-pill-profile").is_none());
    browser.keys(cx, "escape");

    setting(&browser, cx, "tabSwitcherProfiles", "all");
    show(&browser, cx);
    assert_eq!(open_now(&browser).expect("open").chosen(), Some(&work));
    assert!(
        drawn(&browser, cx, "switcher-profile-badge", &work).is_none(),
        "the pill names the picked card's profile"
    );
    for tab in [&home, &earlier] {
        let card = drawn(&browser, cx, "switcher-card", tab).expect("the card");
        let badge = drawn(&browser, cx, "switcher-profile-badge", tab).expect("the badge");
        assert!(inside(card, badge));
        assert!(
            badge.center().y > card.center().y,
            "the badge sits in the card's lower half"
        );
    }
    assert!(inside(
        browser.drawn(cx, "switcher-pill"),
        browser.drawn(cx, "switcher-pill-profile")
    ));

    browser.act(
        cx,
        ardia_state::Action::CloseTabs {
            tabs: vec![earlier],
            last_closes_window: false,
        },
    );
    browser.redraw(cx);
    assert_eq!(
        open_now(&browser).expect("still open").ids,
        [home.clone(), work.clone()],
        "a change while open keeps the other profile's card"
    );
    browser.keys(cx, "escape");

    let _ = sharing.taken();
    assert_eq!(ctrl_tab_once(&browser, cx), Some(vec![home, work.clone()]));
    assert_eq!(browser.active(), work);
    assert_eq!(sharing.take_one("tab_switcher_profile_switches"), 1);
}

#[gpui::test]
fn compact_list_rows_end_with_their_profile_in_one_lane(cx: &mut TestAppContext) {
    let AcrossProfiles {
        browser,
        home,
        earlier,
        work,
    } = across_profiles(cx, "compactList");
    setting(&browser, cx, "tabSwitcherProfiles", "all");
    show(&browser, cx);
    let lanes: Vec<_> = [&home, &work, &earlier]
        .into_iter()
        .map(|tab| {
            let row = drawn(&browser, cx, "switcher-row", tab).expect("the row");
            let title = drawn(&browser, cx, "switcher-pane-label", tab).expect("the title");
            let profile = drawn(&browser, cx, "switcher-row-profile", tab).expect("the profile");
            assert!(title.right() <= profile.left());
            assert!(profile.right() <= row.right());
            profile.right()
        })
        .collect();
    assert!(lanes.windows(2).all(|pair| pair[0] == pair[1]), "{lanes:?}");

    browser.keys(cx, "escape");
    browser.act(
        cx,
        ardia_state::Action::CloseTabs {
            tabs: vec![work],
            last_closes_window: false,
        },
    );
    show(&browser, cx);
    assert!(
        drawn(&browser, cx, "switcher-row-profile", &earlier).is_none(),
        "one profile's tabs need no names"
    );
}
