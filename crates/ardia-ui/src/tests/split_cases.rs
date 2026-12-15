use ardia_state::model::TabPin;
use ardia_state::{Action, NewTab, TabId};
use gpui::{
    AppContext as _, Modifiers, MouseButton, Point, TestAppContext, VisualTestContext, point, px,
};

use super::support::{Browser, id_selector as selector, order};
use crate::UiHost;

fn blank_tab(browser: &Browser, cx: &mut TestAppContext) -> TabId {
    let outcome = browser
        .host
        .store()
        .dispatch(Action::NewTab {
            window: browser.window.clone(),
            tab: NewTab {
                background: true,
                ..NewTab::default()
            },
        })
        .expect("a blank tab");
    cx.run_until_parked();
    outcome.tab.expect("a tab id")
}

fn tabs(browser: &Browser, cx: &mut TestAppContext, count: usize) -> Vec<TabId> {
    let tabs = (0..count)
        .map(|i| browser.new_tab(cx, &format!("https://t{i}.test/")))
        .collect();
    browser.settle_rows(cx);
    tabs
}

fn split(browser: &Browser, cx: &mut TestAppContext, panes: &[TabId]) {
    browser.act(
        cx,
        Action::SplitTabs {
            tabs: panes.to_vec(),
            orientation: ardia_state::model::Orientation::Horizontal,
        },
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
}

fn pin_rows(browser: &Browser, cx: &mut TestAppContext, tabs: &[TabId]) {
    browser.act(
        cx,
        Action::PinTabs {
            tabs: tabs.to_vec(),
            pin: Some(TabPin::Row),
        },
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
}

fn panes_of(browser: &Browser, tab: &TabId) -> Option<Vec<TabId>> {
    browser.state().split_of(tab.as_str()).map(|s| s.tab_ids())
}

fn row(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) -> gpui::Bounds<gpui::Pixels> {
    browser
        .bounds(cx, selector("tab-row", tab.as_str()))
        .unwrap_or_else(|| panic!("row {tab:?} is on screen"))
}

fn chip(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) -> gpui::Bounds<gpui::Pixels> {
    browser
        .bounds(cx, selector("split-pane", tab.as_str()))
        .unwrap_or_else(|| panic!("pane chip {tab:?} is on screen"))
}

fn hover(browser: &Browser, cx: &mut TestAppContext, at: Point<gpui::Pixels>) {
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
}

fn lift(visual: &mut VisualTestContext, from: Point<gpui::Pixels>, by: Point<gpui::Pixels>) {
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(from + by, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
}

fn glide(visual: &mut VisualTestContext, to: Point<gpui::Pixels>) {
    for _ in 0..2 {
        visual.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
    }
}

fn release(visual: &mut VisualTestContext, at: Point<gpui::Pixels>) {
    visual.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
}

fn down(by: f32) -> Point<gpui::Pixels> {
    point(px(0.), px(by))
}

fn owner_split(browser: &Browser, cx: &mut TestAppContext) -> (TabId, TabId, Vec<TabId>) {
    let list = tabs(browser, cx, 4);
    let first = blank_tab(browser, cx);
    let second = blank_tab(browser, cx);
    split(browser, cx, &[first.clone(), second.clone()]);
    browser.act(cx, Action::ActivateTab { tab: first.clone() });
    browser.redraw(cx);
    browser.settle_rows(cx);
    (first, second, list)
}

fn close_pane(browser: &Browser, cx: &mut TestAppContext, pane: &TabId) {
    let at = chip(browser, cx, pane);
    hover(browser, cx, at.center());
    browser.click(cx, selector("split-pane-close", pane.as_str()));
    browser.redraw(cx);
}

fn hero(browser: &Browser) -> Option<TabId> {
    crate::omnibox::hero::hero_shown(&browser.state(), browser.window.as_str())
}

#[gpui::test]
fn an_empty_pinned_pane_closes_from_its_close_button(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (first, second, _) = owner_split(&browser, cx);
    pin_rows(&browser, cx, &[first.clone(), second.clone()]);
    browser.act(cx, Action::ActivateTab { tab: first.clone() });
    browser.redraw(cx);
    close_pane(&browser, cx, &second);
    let state = browser.state();
    assert!(
        state.tab(second.as_str()).is_none(),
        "the empty pane closed"
    );
    assert!(
        state.split_of(first.as_str()).is_none(),
        "a lone pane is no split"
    );
    assert_eq!(browser.active(), first, "the other pane stays shown");
    assert!(
        state
            .tab(first.as_str())
            .is_some_and(|t| t.pin.as_ref().is_some_and(TabPin::is_row)),
        "the other pane stays pinned"
    );
}

#[gpui::test]
fn an_empty_list_pane_closes_from_its_close_button(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (first, second, _) = owner_split(&browser, cx);
    close_pane(&browser, cx, &second);
    let state = browser.state();
    assert!(state.tab(second.as_str()).is_none());
    assert!(state.split_of(first.as_str()).is_none());
    assert_eq!(browser.active(), first);
}

#[gpui::test]
fn the_shown_empty_pane_closes_from_its_close_button(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (first, second, _) = owner_split(&browser, cx);
    pin_rows(&browser, cx, &[first.clone(), second.clone()]);
    browser.act(
        cx,
        Action::ActivateTab {
            tab: second.clone(),
        },
    );
    browser.redraw(cx);
    close_pane(&browser, cx, &second);
    let state = browser.state();
    assert!(state.tab(second.as_str()).is_none());
    assert_eq!(browser.active(), first, "the pane beside it comes forward");
    assert!(hero(&browser).is_none() || state.split_of(first.as_str()).is_none());
}

#[gpui::test]
fn pressing_a_pane_close_does_not_show_that_pane(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (first, second, _) = owner_split(&browser, cx);
    pin_rows(&browser, cx, &[first.clone(), second.clone()]);
    browser.act(cx, Action::ActivateTab { tab: first.clone() });
    browser.redraw(cx);
    let close = hover_close(&browser, cx, &second);
    cx.executor().advance_clock(super::support::CLICK_REACH);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(close.center(), MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(browser.active(), first, "the press alone switches nothing");
    release(&mut visual, close.center());
}

fn grouped_split(
    cx: &mut TestAppContext,
    count: usize,
    width: f64,
    folders: &[&str],
) -> (Browser, Vec<TabId>) {
    let browser = Browser::open(cx);
    super::support::apply_settings(
        &browser,
        cx,
        ardia_state::settings::SettingsPatch::new().set("sidebarWidth", width),
    );
    let panes = tabs(&browser, cx, count);
    split(&browser, cx, &panes);
    for &name in folders {
        browser.act(
            cx,
            Action::CreateGroup {
                tabs: panes.clone(),
                name: name.into(),
            },
        );
    }
    browser.settle_rows(cx);
    (browser, panes)
}

fn hover_close(
    browser: &Browser,
    cx: &mut TestAppContext,
    tab: &TabId,
) -> gpui::Bounds<gpui::Pixels> {
    let pane = chip(browser, cx, tab);
    hover(browser, cx, pane.center());
    let close = browser
        .bounds(cx, selector("split-pane-close", tab.as_str()))
        .expect("the hovered pane shows Close");
    assert!(
        close.left() >= pane.left() && close.right() <= pane.right(),
        "Close {close:?} spills out of {pane:?}"
    );
    close
}

fn painted_pane_title(
    browser: &Browser,
    cx: &mut TestAppContext,
    pane: gpui::Bounds<gpui::Pixels>,
) -> gpui::Bounds<gpui::Pixels> {
    use crate::primitives::fade_label::take_painted_labels;

    let _ = take_painted_labels();
    cx.update_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    })
    .expect("the window is open");
    take_painted_labels()
        .into_iter()
        .find(|(bounds, ink)| {
            pane.contains(&bounds.center()) && bounds.size.width > px(0.) && ink.a > 0.
        })
        .expect("the pane paints a visible title")
        .0
}

#[gpui::test]
fn grouped_split_controls_keep_the_nested_title_still_on_hover(cx: &mut TestAppContext) {
    let (browser, panes) = grouped_split(cx, 2, 160., &["Outer", "Inner"]);
    let first = chip(&browser, cx, &panes[0]);
    let gap = point(first.right() + px(2.), first.center().y);
    for tab in &panes {
        let pane = chip(&browser, cx, tab);
        let resting = painted_pane_title(&browser, cx, pane);
        let close = hover_close(&browser, cx, tab);
        let hovered = painted_pane_title(&browser, cx, pane);
        assert_eq!(hovered.origin, resting.origin);
        assert!(hovered.right() <= close.left());
        hover(&browser, cx, gap);
        assert!(
            browser
                .bounds(cx, selector("split-pane-close", tab.as_str()))
                .is_none()
        );
        assert_eq!(painted_pane_title(&browser, cx, pane), resting);
    }
}

#[gpui::test]
fn a_narrow_pane_drops_its_favicon_for_the_speaker_whether_hovered_or_not(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let (browser, panes) = grouped_split(cx, 2, 160., &["Outer", "Inner"]);
    let first = &panes[0];
    super::tab_speaker::audible(&browser, cx, first);
    super::tab_speaker::step(&browser, cx, crate::sidebar::tab_badge_motion::BADGE_MS);
    let speaker = selector("pane-mute", first.as_str());
    for (width, title_left, speaker_left) in [
        (171., 6., None),
        (172., 26., None),
        (198., 28., Some(6.)),
        (215., 28., Some(6.)),
        (216., 48., Some(26.)),
    ] {
        hover(&browser, cx, point(px(1.), px(400.)));
        super::support::apply_settings(
            &browser,
            cx,
            ardia_state::settings::SettingsPatch::new().set("sidebarWidth", width),
        );
        browser.settle_rows(cx);
        let pane = chip(&browser, cx, first);
        let title = painted_pane_title(&browser, cx, pane);
        let resting = browser.bounds(cx, speaker);
        assert_eq!(title.left() - pane.left(), px(title_left));
        assert_eq!(
            resting.map(|b| b.left() - pane.left()),
            speaker_left.map(px)
        );
        let close = hover_close(&browser, cx, first);
        assert_eq!(browser.bounds(cx, speaker), resting);
        let title_end = close.left() - px(crate::sidebar::tab_row::PANE_CLOSE_INSET);
        assert!(title.left() <= title_end);
        if title.left() < title_end {
            assert_eq!(painted_pane_title(&browser, cx, pane).origin, title.origin);
        }
    }
}

#[gpui::test]
fn grouped_split_controls_close_only_the_nested_pane(cx: &mut TestAppContext) {
    let (browser, panes) = grouped_split(cx, 2, 160., &["Outer", "Inner"]);
    let first = &panes[0];
    assert_eq!(chip(&browser, cx, first).size.width, px(46.));
    let close = hover_close(&browser, cx, first);
    browser.click_at(cx, point(close.right() - px(1.), close.center().y));
    assert!(browser.state().tab(first.as_str()).is_none());
    assert!(browser.state().tab(panes[1].as_str()).is_some());
}

fn press_first_pane(browser: &Browser, cx: &mut TestAppContext, panes: &[TabId]) {
    let first = &panes[0];
    assert_eq!(browser.active(), panes[1]);
    let title = browser.state().tab(first.as_str()).unwrap().display_title();
    assert!(super::a11y_scenes_browser::press(
        cx,
        browser.handle.into(),
        gpui::accesskit::Role::Button,
        &title,
    ));
    assert_eq!(panes_of(browser, first).as_deref(), Some(panes));
    assert!(!browser.state().tab(first.as_str()).unwrap().muted);
    assert_eq!(&browser.active(), first);
}

#[gpui::test]
fn grouped_split_controls_ax_press_over_close(cx: &mut TestAppContext) {
    let (browser, panes) = grouped_split(cx, 2, 160., &["Outer", "Inner"]);
    let close = hover_close(&browser, cx, &panes[0]);
    assert!(close.contains(&chip(&browser, cx, &panes[0]).center()));
    press_first_pane(&browser, cx, &panes);
}

#[gpui::test]
fn grouped_split_controls_ax_press_over_speaker(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let (browser, panes) = grouped_split(cx, 2, 200., &["Music"]);
    let first = &panes[0];
    super::tab_speaker::audible(&browser, cx, first);
    super::tab_speaker::step(&browser, cx, crate::sidebar::tab_badge_motion::BADGE_MS);
    let speaker = browser
        .bounds(cx, selector("pane-mute", first.as_str()))
        .unwrap();
    assert!(speaker.contains(&chip(&browser, cx, first).center()));
    press_first_pane(&browser, cx, &panes);
}

#[gpui::test]
fn grouped_split_controls_follow_the_three_pane_drop_slots(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let (browser, panes) = grouped_split(cx, 3, 160., &["Outer", "Inner"]);
    let first = chip(&browser, cx, &panes[0]);
    let second = chip(&browser, cx, &panes[1]);
    let from = point(first.left() + px(2.), first.center().y);
    let to = point(second.left() + px(2.), second.center().y);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    lift(&mut visual, from, point(px(12.), px(0.)));
    glide(&mut visual, to);
    let width = crate::sidebar::drag::with_drag(browser.window.as_str(), |s| {
        s.grip
            .ghost
            .as_ref()
            .and_then(|g| g.chip)
            .expect("a lifted pane")
            .0
    });
    assert!(
        (width - f32::from(first.size.width)).abs() <= 1.,
        "the {width} pt drag preview should match {first:?}"
    );
    release(&mut visual, to);
    assert_eq!(
        panes_of(&browser, &panes[0]),
        Some(vec![panes[1].clone(), panes[0].clone(), panes[2].clone()])
    );
    browser.settle_rows(cx);
    hover_close(&browser, cx, &panes[0]);
}

#[gpui::test]
fn a_dragged_split_row_ghost_shows_its_panes_not_a_count(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let t = tabs(&browser, cx, 4);
    split(&browser, cx, &[t[1].clone(), t[2].clone()]);
    let id = browser
        .state()
        .split_of(t[1].as_str())
        .map(|s| s.id.clone())
        .expect("a split");
    let r = browser
        .bounds(cx, selector("split-row", id.as_str()))
        .expect("the split row");
    let onto = row(&browser, cx, &t[3]);
    let edge = point(r.center().x, r.bottom() - px(1.));
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    lift(&mut visual, edge, down(14.));
    glide(&mut visual, onto.center());
    let panes = crate::sidebar::drag::with_drag(browser.window.as_str(), |s| {
        s.grip.ghost.as_ref().map(|g| {
            matches!(
                &g.art,
                Some(crate::sidebar::drag::GhostArt::Panes(p)) if p.panes.len() == 2
            )
        })
    });
    assert_eq!(
        panes,
        Some(true),
        "the ghost is the split row with both panes"
    );
    assert!(
        visual.debug_bounds("drag-ghost-count").is_none(),
        "no count badge on a split ghost"
    );
    release(&mut visual, onto.center());
    assert_eq!(
        panes_of(&browser, &t[1]),
        Some(vec![t[1].clone(), t[2].clone()])
    );
}

#[gpui::test]
fn joining_a_grouped_tab_keeps_the_group_in_place_and_orders_tabs_as_panes(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let t = tabs(&browser, cx, 4);
    browser.act(
        cx,
        Action::CreateGroup {
            tabs: vec![t[1].clone(), t[2].clone()],
            name: "Work".into(),
        },
    );
    let before: Vec<TabId> = order(&browser);
    browser.act(
        cx,
        Action::DropIntoSplit {
            tab: t[3].clone(),
            anchor: t[2].clone(),
            side: ardia_state::splits::SplitSide::Left,
        },
    );
    let after = order(&browser);
    let at = |o: &[TabId], tab: &TabId| o.iter().position(|x| x == tab).expect("listed");
    assert_eq!(
        panes_of(&browser, &t[2]),
        Some(vec![t[3].clone(), t[2].clone()])
    );
    assert_eq!(
        at(&after, &t[1]),
        at(&before, &t[1]),
        "the group stays put: {after:?}"
    );
    assert_eq!(
        at(&after, &t[3]) + 1,
        at(&after, &t[2]),
        "tab order follows the panes: {after:?}"
    );
    assert_eq!(
        browser
            .state()
            .group_of(t[3].as_str())
            .map(|g| g.tab_ids.clone()),
        Some(vec![t[1].clone(), t[3].clone(), t[2].clone()])
    );
}

#[gpui::test]
fn an_empty_pane_dragged_out_of_a_pinned_split_lands_in_the_list(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (first, second, list) = owner_split(&browser, cx);
    pin_rows(&browser, cx, &[first.clone(), second.clone()]);
    let pane = chip(&browser, cx, &second);
    let onto = row(&browser, cx, &list[1]);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    lift(&mut visual, pane.center(), down(14.));
    let target = onto.center() + down(8.);
    glide(&mut visual, target);
    release(&mut visual, target);
    let state = browser.state();
    assert!(state.split_of(second.as_str()).is_none());
    assert!(state.tab(second.as_str()).is_some_and(|t| t.pin.is_none()));
    assert!(state.tab(first.as_str()).is_some_and(|t| t.pin.is_some()));
}

#[gpui::test]
fn escape_closes_an_empty_pinned_pane(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (first, second, _) = owner_split(&browser, cx);
    pin_rows(&browser, cx, &[first.clone(), second.clone()]);
    browser.act(
        cx,
        Action::ActivateTab {
            tab: second.clone(),
        },
    );
    browser.redraw(cx);
    browser.keys(cx, "escape");
    let state = browser.state();
    assert!(
        state.tab(second.as_str()).is_none(),
        "Escape closed the empty pane"
    );
    assert!(state.split_of(first.as_str()).is_none());
    assert_eq!(browser.active(), first);
}

#[gpui::test]
fn nested_split_drag_uses_the_visible_pane_during_a_fold(cx: &mut TestAppContext) {
    use super::nested_fold::{Active, nested, set_folded};
    use super::support::SteppedClock;
    use crate::sidebar::{drag, motion_clock};

    let _clock = SteppedClock::start();
    let world = nested(cx, 20, Active::Inner);
    let browser = &world.browser;
    let pane = &world.tabs[4];
    split(browser, cx, &world.tabs[3..5]);
    browser.act(cx, Action::ActivateTab { tab: pane.clone() });
    let expanded = chip(browser, cx, pane);
    set_folded(browser, cx, &world.outer, true);
    browser.redraw(cx);
    motion_clock::advance(std::time::Duration::from_millis(32));
    browser.redraw(cx);
    let visible = chip(browser, cx, pane);
    let split = browser.state().split_of(pane.as_str()).unwrap().id.clone();
    let row = browser
        .bounds(cx, selector("split-row", split.as_str()))
        .unwrap();
    assert!(visible.size.width > expanded.size.width);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    lift(&mut visual, visible.center(), down(12.));
    let (width, offset) = drag::with_drag(browser.window.as_str(), |drag| {
        drag.grip.ghost.as_ref()?.chip
    })
    .expect("dragging the second pane");
    release(&mut visual, visible.center() + down(12.));
    assert!((crate::scale::px(width) - visible.size.width).abs() <= px(1.));
    assert!((crate::scale::px(offset) - (visible.left() - row.left())).abs() <= px(1.));
}
