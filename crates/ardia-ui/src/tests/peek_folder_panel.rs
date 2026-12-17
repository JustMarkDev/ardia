use std::time::Duration;

use ardia_state::{GroupId, TabId};
use gpui::{Modifiers, Pixels, Point, TestAppContext, VisualTestContext, point, px};

use super::nested_fold::set_folded;
use super::support::{Browser, SteppedClock, peeking};
use crate::sidebar::group_list::{group_panel_key, group_panel_query};
use crate::sidebar::hover_card::shown_tab;

struct PeekedFolder {
    browser: Browser,
    group: GroupId,
    tabs: Vec<TabId>,
    outside: TabId,
    _clock: SteppedClock,
}

fn frames(visual: &mut VisualTestContext, count: usize) {
    for _ in 0..count {
        visual.executor().advance_clock(Duration::from_millis(16));
        crate::sidebar::motion_clock::advance(Duration::from_millis(16));
        visual.update(|window, _| window.refresh());
        visual.run_until_parked();
    }
}

fn glide(visual: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    for i in 1..=20 {
        let t = i as f32 / 20.0;
        let at = point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
        visual.simulate_mouse_move(at, None, Modifiers::none());
        frames(visual, 1);
    }
}

impl PeekedFolder {
    fn open(cx: &mut TestAppContext, side: &str) -> PeekedFolder {
        let clock = SteppedClock::start();
        let browser = Browser::open(cx);
        browser.patch(
            cx,
            ardia_state::settings::SettingsPatch::new().set("sidebarSide", side),
        );
        let tabs: Vec<TabId> = ["https://alpha.test/", "https://beta.test/"]
            .iter()
            .map(|url| browser.new_tab(cx, url))
            .collect();
        let outside = browser.new_tab(cx, "https://outside.test/");
        browser.group_tabs(cx, tabs.clone(), "Folded", false);
        browser.redraw(cx);
        let group = browser
            .state()
            .groups
            .values()
            .find(|g| g.name == "Folded")
            .map(|g| g.id.clone())
            .expect("the group");
        set_folded(&browser, cx, &group, true);
        browser.settle_rows(cx);
        browser.keys(cx, "cmd-s");
        browser.update(cx, |view, _, _| view.snap_dock(0.0));
        browser.redraw(cx);
        PeekedFolder {
            browser,
            group,
            tabs,
            outside,
            _clock: clock,
        }
    }

    fn visual(&self, cx: &mut TestAppContext) -> VisualTestContext {
        self.browser.visual(cx)
    }

    fn trailing(&self) -> bool {
        self.browser.state().settings.sidebar_side == ardia_state::model::SidebarSide::Right
    }

    fn peek_with_pointer(&self, cx: &mut TestAppContext) -> VisualTestContext {
        let page = self.browser.drawn(cx, "page");
        let mut visual = self.visual(cx);
        let width = visual.update(|window, _| window.viewport_size().width);
        let edge_x = if self.trailing() {
            width - px(1.)
        } else {
            px(1.)
        };
        visual.simulate_mouse_move(page.center(), None, Modifiers::none());
        visual.run_until_parked();
        visual.simulate_mouse_move(point(edge_x, page.center().y), None, Modifiers::none());
        visual.run_until_parked();
        assert!(peeking(&self.browser), "the pointer at the edge peeks");
        self.browser.update(cx, |view, window, cx| {
            view.peek.snap(1.0);
            window.refresh();
            cx.notify();
        });
        self.browser.redraw(cx);
        let mut visual = self.visual(cx);
        frames(&mut visual, 40);
        assert!(
            visual.debug_bounds("peek-sidebar").is_some(),
            "the floating sidebar is drawn"
        );
        visual
    }

    fn hover_row(
        &self,
        visual: &mut VisualTestContext,
        row: &'static str,
        card: &'static str,
    ) -> Point<Pixels> {
        let at = visual
            .debug_bounds(row)
            .expect("the row in the floating sidebar")
            .center();
        let inside = visual
            .debug_bounds("peek-sidebar")
            .expect("the floating sidebar")
            .center();
        glide(visual, inside, at);
        visual.simulate_mouse_move(at + point(px(1.), px(0.)), None, Modifiers::none());
        let mut waited = 0;
        while visual.debug_bounds(card).is_none() {
            frames(visual, 1);
            waited += 16;
            assert!(waited < 2000, "the row's card shows once the pointer rests");
        }
        frames(visual, 30);
        at
    }

    fn far_side(&self, card: gpui::Bounds<Pixels>) -> Point<Pixels> {
        if self.trailing() {
            point(card.origin.x + px(12.), card.center().y)
        } else {
            point(card.right() - px(12.), card.center().y)
        }
    }

    fn panel_shown(&self) -> bool {
        shown_tab(self.browser.window.as_str()) == Some(group_panel_key(&self.group))
    }
}

fn rest_on_the_panel(
    folder: &PeekedFolder,
    visual: &mut VisualTestContext,
    side: &str,
) -> Point<Pixels> {
    let header = folder.hover_row(visual, "group-header", "group-panel");
    let panel = visual.debug_bounds("group-panel").expect("the panel");
    let sidebar = visual.debug_bounds("peek-sidebar").expect("the sidebar");
    let far = folder.far_side(panel);
    assert!(
        !sidebar.contains(&far),
        "{side}: the far side of the panel lies outside the floating sidebar"
    );
    glide(visual, header, far);
    frames(visual, 60);
    assert!(
        peeking(&folder.browser),
        "{side}: the floating sidebar stays out while the pointer rests on its folder's panel"
    );
    assert!(
        folder.panel_shown(),
        "{side}: the folder's panel stays up while the pointer rests on it"
    );
    assert!(visual.debug_bounds("peek-sidebar").is_some());
    assert!(visual.debug_bounds("group-panel").is_some());
    far
}

fn onto_the_panel_keeps_both_open(cx: &mut TestAppContext, side: &str) {
    let folder = PeekedFolder::open(cx, side);
    let mut visual = folder.peek_with_pointer(cx);
    let far = rest_on_the_panel(&folder, &mut visual, side);

    let page = folder.browser.drawn(cx, "page");
    glide(&mut visual, far, page.center());
    frames(&mut visual, 60);
    assert!(
        !peeking(&folder.browser),
        "{side}: the floating sidebar closes once the pointer leaves it and its open folder panel"
    );
    assert!(
        !folder.panel_shown(),
        "{side}: the open folder panel closes once the pointer leaves it"
    );
    let mut visual = folder.visual(cx);
    frames(&mut visual, 4);
    assert!(
        visual.debug_bounds("peek-sidebar").is_none(),
        "{side}: the floating sidebar slid away"
    );
    assert!(
        visual.debug_bounds("group-panel").is_none(),
        "{side}: the folder's panel closed with it"
    );

    let mut visual = folder.peek_with_pointer(cx);
    rest_on_the_panel(&folder, &mut visual, side);
    visual.simulate_input("be");
    frames(&mut visual, 10);
    let (window, key) = (
        folder.browser.window.as_str().to_owned(),
        group_panel_key(&folder.group),
    );
    assert_eq!(
        visual.update(|_, cx| group_panel_query(&window, &key, cx)),
        Some("be".to_owned()),
        "{side}: typing over the reopened panel reaches its search field"
    );
    assert!(
        peeking(&folder.browser),
        "{side}: typing keeps the peek out"
    );
    let beta: &'static str = format!("group-panel-row:{}", folder.tabs[1]).leak();
    let beta_row = visual
        .debug_bounds(beta)
        .expect("the matching tab's row in the panel")
        .center();
    visual.simulate_mouse_move(beta_row, None, Modifiers::none());
    frames(&mut visual, 4);
    visual.simulate_click(beta_row, Modifiers::none());
    frames(&mut visual, 4);
    assert_eq!(
        folder.browser.active(),
        folder.tabs[1],
        "{side}: a click on a tab in the panel opens it"
    );
}

#[gpui::test]
fn moving_onto_a_folded_groups_panel_keeps_the_floating_left_sidebar_out(cx: &mut TestAppContext) {
    onto_the_panel_keeps_both_open(cx, "left");
}

#[gpui::test]
fn moving_onto_a_folded_groups_panel_keeps_the_floating_right_sidebar_out(cx: &mut TestAppContext) {
    onto_the_panel_keeps_both_open(cx, "right");
}

fn onto_the_tab_card_keeps_both_open(cx: &mut TestAppContext, side: &str) {
    let folder = PeekedFolder::open(cx, side);
    let mut visual = folder.peek_with_pointer(cx);
    let row = super::support::tab_row_selector(&folder.outside);
    let at = folder.hover_row(&mut visual, row, "tab-hover-card");
    let card = visual
        .debug_bounds("tab-hover-card")
        .expect("the tab's card");
    let sidebar = visual.debug_bounds("peek-sidebar").expect("the sidebar");
    let far = folder.far_side(card);
    assert!(
        !sidebar.contains(&far),
        "{side}: the far side of the card lies outside the floating sidebar"
    );
    glide(&mut visual, at, far);
    frames(&mut visual, 60);
    assert!(
        peeking(&folder.browser),
        "{side}: the floating sidebar stays out while the pointer rests on a tab's card"
    );
    assert_eq!(
        shown_tab(folder.browser.window.as_str()),
        Some(folder.outside.clone()),
        "{side}: the tab's card stays up while the pointer rests on it"
    );

    let page = folder.browser.drawn(cx, "page");
    let mut visual = folder.visual(cx);
    glide(&mut visual, far, page.center());
    frames(&mut visual, 60);
    assert!(
        !peeking(&folder.browser),
        "{side}: the floating sidebar closes once the pointer leaves it and the card"
    );
    assert!(visual.debug_bounds("peek-sidebar").is_none());
    assert!(visual.debug_bounds("tab-hover-card").is_none());
}

#[gpui::test]
fn moving_onto_a_tab_card_keeps_the_floating_left_sidebar_out(cx: &mut TestAppContext) {
    onto_the_tab_card_keeps_both_open(cx, "left");
}

#[gpui::test]
fn moving_onto_a_tab_card_keeps_the_floating_right_sidebar_out(cx: &mut TestAppContext) {
    onto_the_tab_card_keeps_both_open(cx, "right");
}
