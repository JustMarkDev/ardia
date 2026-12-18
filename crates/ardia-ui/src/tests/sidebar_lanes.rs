use std::time::Duration;

use ardia_state::model::TabPin;
use ardia_state::{Action, GroupId, ProfileId, TabId};
use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};

use super::support::{Browser, FRAME, SteppedClock, id_selector as selector, order, pin_of};
use crate::sidebar::motion_clock;

fn row(tab: &TabId) -> &'static str {
    selector("tab-row", tab.as_str())
}

fn group_of(browser: &Browser, tab: &TabId) -> Option<GroupId> {
    browser.state().group_of(tab.as_str()).map(|g| g.id.clone())
}

fn split_row(browser: &Browser, tab: &TabId) -> &'static str {
    let split = browser
        .state()
        .split_of(tab.as_str())
        .expect("a split")
        .id
        .clone();
    selector("split-row", split.as_str())
}

fn split(browser: &Browser, cx: &mut TestAppContext, tabs: &[&TabId]) {
    browser.split_tabs(
        cx,
        tabs.iter().map(|t| (*t).clone()).collect(),
        ardia_state::model::Orientation::Horizontal,
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
}

fn pin_row(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) {
    browser.set_pin(cx, tab, Some(TabPin::Row));
}

fn group(browser: &Browser, cx: &mut TestAppContext, tabs: &[&TabId], name: &str) -> GroupId {
    browser.create_group(cx, tabs.iter().map(|t| (*t).clone()).collect(), name);
    browser.redraw(cx);
    group_of(browser, tabs[0]).expect("a group")
}

fn fold(browser: &Browser, cx: &mut TestAppContext, group: &GroupId, collapsed: bool) {
    browser.update_group(
        cx,
        group,
        ardia_state::actions::GroupPatch {
            collapsed: Some(collapsed),
            ..Default::default()
        },
    );
}

fn advance(cx: &mut TestAppContext, by: Duration) {
    assert!(motion_clock::stepped());
    motion_clock::advance(by);
    cx.executor().advance_clock(by);
}

fn lift_at(visual: &mut VisualTestContext, from: gpui::Point<gpui::Pixels>) {
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        from + point(px(0.), px(12.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
}

fn move_to(visual: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>, times: usize) {
    for _ in 0..times {
        visual.simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
    }
}

fn rest_on(visual: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>) {
    move_to(visual, at, 2);
    advance(
        visual,
        Duration::from_millis(crate::sidebar::drag::SPLIT_HOLD_DEBOUNCE_MS + 40),
    );
    visual.simulate_mouse_move(
        at + point(px(1.), px(0.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
}

fn work_profile(browser: &Browser, cx: &mut TestAppContext) -> ProfileId {
    browser.create_profile(cx, "Work", Some(ardia_theme::ProfileColor::Green));
    let state = browser.state();
    let home = state
        .window(browser.window.as_str())
        .expect("window")
        .profile_id
        .clone();
    state
        .profile_order
        .iter()
        .find(|p| **p != home)
        .cloned()
        .expect("the new profile")
}

fn switch_to(browser: &Browser, cx: &mut TestAppContext, profile: &ProfileId) {
    browser.switch_profile(cx, profile);
}

fn page_to(browser: &Browser, profile: &ProfileId) {
    let index = browser
        .state()
        .profile_order
        .iter()
        .position(|p| p == profile)
        .expect("listed");
    crate::sidebar::pager::with_pager(browser.window.as_str(), |pager| {
        pager.page_to(profile, index, motion_clock::now(), true)
    });
    crate::UiHost::dispatch(
        &*browser.host,
        Action::SwitchProfile {
            window: browser.window.clone(),
            profile: profile.clone(),
        },
    );
}

fn wait_out_paging(browser: &Browser, cx: &mut TestAppContext) {
    let deadline = motion_clock::now() + Duration::from_secs(3);
    while crate::sidebar::pager::paging(browser.window.as_str()) {
        assert!(motion_clock::now() < deadline, "pager never came to rest");
        advance(cx, FRAME);
        browser.redraw(cx);
    }
    let until = motion_clock::now() + Duration::from_millis(100);
    while motion_clock::now() < until {
        advance(cx, FRAME);
        browser.redraw(cx);
    }
}

#[gpui::test]
fn a_split_row_beside_a_pinned_pane_drags_only_its_own_panes(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let a = browser.new_tab(cx, "https://a.test/");
    let b = browser.new_tab(cx, "https://b.test/");
    let c = browser.new_tab(cx, "https://c.test/");
    let d = browser.new_tab(cx, "https://d.test/");
    split(&browser, cx, &[&a, &b, &c]);
    pin_row(&browser, cx, &c);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let from = browser.drawn(cx, split_row(&browser, &a));
    let onto = browser.drawn(cx, row(&d));
    let mut visual = browser.visual(cx);
    lift_at(&mut visual, from.center());
    let target = onto.center() + point(px(0.), px(8.));
    move_to(&mut visual, target, 2);
    visual.simulate_mouse_up(target, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(pin_of(&browser, &c), Some(TabPin::Row));
    assert_eq!(pin_of(&browser, &a), None);
    let order = order(&browser);
    let at = |t: &TabId| order.iter().position(|x| x == t).expect("listed");
    assert!(at(&d) < at(&a) && at(&a) + 1 == at(&b), "{order:?}");
}

#[gpui::test]
fn shift_clicking_a_selected_row_keeps_the_range(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let a = browser.new_tab(cx, "https://a.test/");
    let b = browser.new_tab(cx, "https://b.test/");
    let c = browser.new_tab(cx, "https://c.test/");
    browser.select_tabs(cx, vec![a, b.clone(), c]);
    browser.redraw(cx);
    let at = browser.drawn(cx, row(&b)).center();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(at, MouseButton::Left, Modifiers::shift());
    visual.simulate_mouse_up(at, MouseButton::Left, Modifiers::shift());
    visual.run_until_parked();
    let state = browser.state();
    let selection = &state
        .window(browser.window.as_str())
        .expect("window")
        .chrome
        .selection;
    assert!(selection.len() > 1, "{selection:?}");
    assert!(selection.contains(&b));
}

#[gpui::test]
fn a_tab_rested_on_a_pinned_split_row_joins_it_pinned(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    browser.hold_makes(cx, "split");
    let p = browser.new_tab(cx, "https://p.test/");
    let q = browser.new_tab(cx, "https://q.test/");
    let c = browser.new_tab(cx, "https://c.test/");
    pin_row(&browser, cx, &p);
    pin_row(&browser, cx, &q);
    split(&browser, cx, &[&p, &q]);
    let from = browser.drawn(cx, row(&c));
    let onto = browser.drawn(cx, split_row(&browser, &p));
    let mut visual = browser.visual(cx);
    lift_at(&mut visual, from.center());
    let target = point(onto.origin.x + onto.size.width * 0.75, onto.center().y);
    rest_on(&mut visual, target);
    visual.simulate_mouse_up(
        target + point(px(1.), px(0.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert_eq!(
        browser.state().split_of(c.as_str()).map(|s| s.tab_ids()),
        Some(vec![p, q, c.clone()])
    );
    assert_eq!(pin_of(&browser, &c), Some(TabPin::Row));
}

#[gpui::test]
fn a_tab_split_onto_a_pinned_row_takes_the_rows_lane(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    browser.hold_makes(cx, "split");
    let p = browser.new_tab(cx, "https://p.test/");
    let c = browser.new_tab(cx, "https://c.test/");
    pin_row(&browser, cx, &p);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let from = browser.drawn(cx, row(&c));
    let onto = browser.drawn(cx, row(&p));
    let mut visual = browser.visual(cx);
    lift_at(&mut visual, from.center());
    let target = point(onto.origin.x + onto.size.width * 0.25, onto.center().y);
    rest_on(&mut visual, target);
    visual.simulate_mouse_up(
        target + point(px(1.), px(0.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert_eq!(
        browser.state().split_of(p.as_str()).map(|s| s.tab_ids()),
        Some(vec![c.clone(), p.clone()])
    );
    assert_eq!(pin_of(&browser, &c), Some(TabPin::Row));
    assert_eq!(pin_of(&browser, &p), Some(TabPin::Row));
}

#[gpui::test]
fn the_outgoing_profiles_collapsed_group_takes_no_drop(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let g1 = browser.new_tab(cx, "https://g1.test/");
    let g2 = browser.new_tab(cx, "https://g2.test/");
    let d = browser.new_tab(cx, "https://d.test/");
    let e = browser.new_tab(cx, "https://e.test/");
    let g = group(&browser, cx, &[&g1, &g2], "G");
    fold(&browser, cx, &g, true);
    let work = work_profile(&browser, cx);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let header = browser.drawn(cx, "group-header");
    let from = browser.drawn(cx, row(&d));
    let neutral = browser.drawn(cx, row(&e)).center();
    let mut visual = browser.visual(cx);
    lift_at(&mut visual, from.center());
    move_to(&mut visual, neutral, 2);
    page_to(&browser, &work);
    advance(cx, FRAME);
    let mut visual = browser.visual(cx);
    visual.run_until_parked();
    assert!(crate::sidebar::pager::paging(browser.window.as_str()));
    let over = header.center();
    move_to(&mut visual, over, 2);
    move_to(&mut visual, over + point(px(1.), px(0.)), 1);
    assert!(crate::sidebar::pager::paging(browser.window.as_str()));
    visual.simulate_mouse_up(
        over + point(px(1.), px(0.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert_ne!(group_of(&browser, &d), Some(g));
}

#[gpui::test]
fn a_group_header_drops_its_hover_after_the_list_scrolls_it_away(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let g1 = browser.new_tab(cx, "https://g1.test/");
    let g2 = browser.new_tab(cx, "https://g2.test/");
    let g = group(&browser, cx, &[&g1, &g2], "G");
    browser.act(
        cx,
        Action::MoveTabs {
            tabs: vec![g1.clone(), g2.clone()],
            window: browser.window.clone(),
            before: browser
                .state()
                .window(browser.window.as_str())
                .and_then(|w| w.tab_ids.first().cloned()),
        },
    );
    for i in 0..40 {
        browser.new_tab(cx, &format!("https://t{i}.test/"));
    }
    browser.redraw(cx);
    browser.settle_rows(cx);
    let header = browser.drawn(cx, "group-header");
    let key = crate::sidebar::group_list::header_hover_key(g.as_str());
    let hovered = |visual: &mut VisualTestContext| {
        visual.update(|window, cx| {
            crate::sidebar::group_list::motion::group_ui(window, cx).innermost(&key)
        })
    };
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(header.center(), None, Modifiers::none());
    visual.run_until_parked();
    assert!(hovered(&mut visual), "the header takes the hover");
    for _ in 0..3 {
        visual.simulate_event(gpui::ScrollEvent {
            position: header.center(),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-120.))),
            ..Default::default()
        });
        visual.run_until_parked();
    }
    let moved = browser.bounds(cx, "group-header");
    assert_ne!(moved, Some(header), "the list scrolled");
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(
        header.center() + point(px(0.), px(3.)),
        None,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert!(!hovered(&mut visual), "the header lets the hover go");
}

#[gpui::test]
fn a_selection_dropped_on_a_collapsed_group_moves_in_together(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let g1 = browser.new_tab(cx, "https://g1.test/");
    let g2 = browser.new_tab(cx, "https://g2.test/");
    let a = browser.new_tab(cx, "https://a.test/");
    let b = browser.new_tab(cx, "https://b.test/");
    let g = group(&browser, cx, &[&g1, &g2], "G");
    fold(&browser, cx, &g, true);
    browser.select_tabs(cx, vec![a.clone(), b.clone()]);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let header = browser.drawn(cx, "group-header");
    let from = browser.drawn(cx, row(&a));
    let mut visual = browser.visual(cx);
    lift_at(&mut visual, from.center());
    move_to(&mut visual, header.center(), 3);
    visual.simulate_mouse_up(header.center(), MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(group_of(&browser, &a), Some(g.clone()));
    assert_eq!(group_of(&browser, &b), Some(g));
}

fn work_with_pinned_row(browser: &Browser, cx: &mut TestAppContext) -> (ProfileId, TabId) {
    let work = work_profile(browser, cx);
    switch_to(browser, cx, &work);
    let pinned = browser.new_tab(cx, "https://w-pinned.test/");
    pin_row(browser, cx, &pinned);
    browser.new_tab(cx, "https://w-list.test/");
    let home = browser
        .state()
        .profile_order
        .iter()
        .find(|p| **p != work)
        .cloned()
        .expect("home");
    switch_to(browser, cx, &home);
    browser.redraw(cx);
    wait_out_paging(browser, cx);
    (work, pinned)
}

#[gpui::test]
fn a_drag_that_pages_to_another_profile_aims_without_a_new_move(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let d = browser.new_tab(cx, "https://d.test/");
    browser.new_tab(cx, "https://e.test/");
    let (work, _) = work_with_pinned_row(&browser, cx);
    let from = browser.drawn(cx, row(&d));
    let mut visual = browser.visual(cx);
    lift_at(&mut visual, from.center());
    let resting = from.center() + point(px(0.), px(12.));
    move_to(&mut visual, resting, 1);
    page_to(&browser, &work);
    wait_out_paging(&browser, cx);
    let window = browser.window.as_str().to_owned();
    assert!(
        crate::sidebar::drag::with_drag(&window, |s| s.aim.spot.is_some()),
        "the drag aims at the new page under the resting pointer"
    );
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_up(resting, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(
        browser
            .state()
            .tab(d.as_str())
            .map(|t| t.profile_id.clone()),
        Some(work)
    );
}

#[gpui::test]
fn a_tab_dropped_among_another_profiles_pinned_rows_is_pinned_there(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let d = browser.new_tab(cx, "https://d.test/");
    browser.new_tab(cx, "https://e.test/");
    let (work, pinned) = work_with_pinned_row(&browser, cx);
    let from = browser.drawn(cx, row(&d));
    let mut visual = browser.visual(cx);
    lift_at(&mut visual, from.center());
    page_to(&browser, &work);
    wait_out_paging(&browser, cx);
    let onto = browser.drawn(cx, row(&pinned));
    let mut visual = browser.visual(cx);
    let target = onto.center() - point(px(0.), px(4.));
    move_to(&mut visual, target, 3);
    visual.simulate_mouse_up(target, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    let state = browser.state();
    assert_eq!(
        state.tab(d.as_str()).map(|t| t.profile_id.clone()),
        Some(work)
    );
    assert_eq!(pin_of(&browser, &d), Some(TabPin::Row));
}

#[gpui::test]
fn a_full_split_refusal_shows_the_source_row_once_the_ghost_lands(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    browser.hold_makes(cx, "split");
    let a = browser.new_tab(cx, "https://a.test/");
    let b = browser.new_tab(cx, "https://b.test/");
    let c = browser.new_tab(cx, "https://c.test/");
    let d = browser.new_tab(cx, "https://d.test/");
    split(&browser, cx, &[&a, &b, &c]);
    let from = browser.drawn(cx, row(&d));
    let onto = browser.drawn(cx, split_row(&browser, &a));
    let mut visual = browser.visual(cx);
    lift_at(&mut visual, from.center());
    let target = point(onto.origin.x + onto.size.width * 0.25, onto.center().y);
    rest_on(&mut visual, target);
    visual.simulate_mouse_up(
        target + point(px(1.), px(0.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert!(browser.state().split_of(d.as_str()).is_none());
    advance(cx, Duration::from_millis(250));
    browser.redraw(cx);
    browser.settle_rows(cx);
    let window = browser.window.as_str();
    assert!(
        !crate::sidebar::drag_motion::row_room(window, &d).is_some_and(|r| r.hidden),
        "the row shows again once the ghost lands"
    );
}

#[gpui::test]
fn a_pinned_section_of_only_live_folders_folds_and_a_new_pin_opens_it(cx: &mut TestAppContext) {
    use crate::sidebar::live_folders::rows::fixtures::{folder, pr};
    use crate::sidebar::live_folders::rows::{FetchState, FolderData, FolderKind, Section, Status};
    let browser = Browser::open(cx);
    let a = browser.new_tab(cx, "https://a.test/");
    let profile = browser.profile();
    let mut live = folder(FolderKind::PullRequests);
    live.after = Some(None);
    live.profile_id = profile.clone();
    let data = FolderData {
        items: vec![pr("1", Section::Authored, None)],
        status: Some(Status {
            state: FetchState::Idle,
            last_fetch: Some(0),
            error: None,
        }),
        ..FolderData::default()
    };
    browser.host.set_live_folder(live, data);
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "pinned-fold").is_some(),
        "a section of only Live Folders has its fold control"
    );
    browser.act(
        cx,
        Action::UpdateProfile {
            profile: profile.clone(),
            patch: ardia_state::actions::ProfilePatch {
                pinned_collapsed: Some(true),
                ..Default::default()
            },
        },
    );
    pin_row(&browser, cx, &a);
    let collapsed = browser
        .state()
        .profile(profile.as_str())
        .and_then(|p| p.pinned_collapsed);
    assert_eq!(
        collapsed,
        Some(false),
        "pinning a tab opens the folded section"
    );
}

#[gpui::test]
fn a_top_app_held_on_another_profiles_tab_moves_there_without_a_split(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    browser.hold_makes(cx, "split");
    let top_app = browser.new_tab(cx, "https://mail.test/");
    browser.set_pin(cx, &top_app, Some(TabPin::TILE));
    browser.new_tab(cx, "https://home.test/");
    let work = work_profile(&browser, cx);
    switch_to(&browser, cx, &work);
    let target = browser.new_tab(cx, "https://w-list.test/");
    browser.new_tab(cx, "https://w-more.test/");
    let home = browser
        .state()
        .profile_order
        .iter()
        .find(|p| **p != work)
        .cloned()
        .expect("home");
    switch_to(&browser, cx, &home);
    browser.redraw(cx);
    wait_out_paging(&browser, cx);
    let tile = browser.drawn(cx, selector("tile", top_app.as_str()));
    let mut visual = browser.visual(cx);
    lift_at(&mut visual, tile.center());
    page_to(&browser, &work);
    wait_out_paging(&browser, cx);
    let onto = browser.drawn(cx, row(&target));
    let right = point(onto.origin.x + onto.size.width * 0.75, onto.center().y);
    let mut visual = browser.visual(cx);
    rest_on(&mut visual, right);
    let window = browser.window.as_str().to_owned();
    assert!(
        crate::sidebar::drag::with_drag(&window, |s| s.aim.preview.is_none()),
        "another profile's tab offers no split for a Top App"
    );
    visual.simulate_mouse_up(right, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    let state = browser.state();
    assert!(state.splits.is_empty(), "no split: {:?}", state.splits);
    assert_eq!(
        state.tab(top_app.as_str()).map(|t| t.profile_id.clone()),
        Some(work),
        "the Top App takes the normal move to the other profile"
    );
}
