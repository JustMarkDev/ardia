use std::ops::Deref;
use std::time::Duration;

use ardia_state::model::{Orientation, TabPin};
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, GroupId, TabId};
use gpui::{
    AppContext as _, Bounds, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels,
    PlatformInput, Point, TestAppContext, VisualTestContext, point, px,
};

use super::support::{Browser, CLICK_REACH, SteppedClock, creep, dot_selector, release, tab_row};
use crate::host::UiHost as _;
use crate::sidebar::drag::{
    DropSpot, SPLIT_HOLD_DEBOUNCE_MS, SPLIT_STAGE_DEBOUNCE_MS, live_drag, split_row_key, with_drag,
};
use crate::sidebar::drag_profiles::PROFILE_HOLD_DEBOUNCE_MS;

const STAGE_DELTA_MS: u64 = SPLIT_STAGE_DEBOUNCE_MS - SPLIT_HOLD_DEBOUNCE_MS;
const WANDER_STEP_MS: u64 = 40;

fn sel(prefix: &str, id: &str) -> &'static str {
    Box::leak(format!("{prefix}:{id}").into_boxed_str())
}

fn down(by: f32) -> Point<Pixels> {
    point(px(0.), px(by))
}

fn right_side(b: Bounds<Pixels>) -> Point<Pixels> {
    point(b.origin.x + b.size.width * 0.75, b.center().y)
}

fn at(order: &[TabId], tab: &TabId) -> usize {
    order
        .iter()
        .position(|t| t == tab)
        .unwrap_or_else(|| panic!("{tab:?} in {order:?}"))
}

struct Drag(VisualTestContext);

impl Drag {
    fn move_to(&mut self, to: Point<Pixels>) {
        self.0
            .simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        self.0.run_until_parked();
    }

    fn lift(&mut self, from: Point<Pixels>, by: Point<Pixels>) {
        self.0
            .simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        self.move_to(from + by);
    }

    fn creep_from(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        self.0
            .simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        creep(&mut self.0, from, to);
    }

    fn glide(&mut self, to: Point<Pixels>) {
        self.move_to(to);
        self.move_to(to);
    }

    fn pass(&mut self, ms: u64) {
        let dt = Duration::from_millis(ms);
        crate::sidebar::motion_clock::advance(dt);
        self.0.executor().advance_clock(dt);
        self.0.run_until_parked();
    }

    fn wait(&mut self, on: Point<Pixels>, ms: u64, nudge: f32) {
        self.pass(ms);
        self.move_to(on + point(px(nudge), px(0.)));
    }

    fn rest(&mut self, on: Point<Pixels>) {
        self.glide(on);
        self.wait(on, SPLIT_HOLD_DEBOUNCE_MS + 40, 1.0);
    }

    fn hold_split(&mut self, on: Point<Pixels>) {
        self.wait(on, STAGE_DELTA_MS + 40, 2.0);
    }

    fn wander(&mut self, on: Point<Pixels>, ms: u64) {
        for step in 1..=ms.div_ceil(WANDER_STEP_MS) {
            self.move_to(on + point(px(if step % 2 == 0 { -8. } else { 8. }), px(0.)));
            self.pass(WANDER_STEP_MS);
        }
    }

    fn idle(&mut self, ms: u64) {
        self.pass(ms);
    }

    fn drop_at(&mut self, p: Point<Pixels>) {
        release(&mut self.0, p);
    }
}

struct Hold<'a> {
    b: Browser,
    cx: &'a mut TestAppContext,
}

impl Deref for Hold<'_> {
    type Target = Browser;
    fn deref(&self) -> &Browser {
        &self.b
    }
}

impl<'a> Hold<'a> {
    fn open(cx: &'a mut TestAppContext, count: usize) -> (Self, Vec<TabId>) {
        for w in cx.update(|cx| cx.windows()) {
            let _ = w.update(cx, |_, w, _| w.remove_window());
        }
        cx.run_until_parked();
        let b = Browser::open(cx);
        let tabs = (0..count)
            .map(|i| b.new_tab(cx, &format!("https://t{i}.test/")))
            .collect();
        b.settle_rows(cx);
        (Self { b, cx }, tabs)
    }

    fn split_drag(cx: &'a mut TestAppContext) -> (Self, TabId, TabId) {
        for w in cx.update(|cx| cx.windows()) {
            let _ = w.update(cx, |_, w, _| w.remove_window());
        }
        cx.run_until_parked();
        let b = Browser::open(cx);
        let first = b.active();
        let second = b.new_tab(cx, "https://second.test/");
        let patch = SettingsPatch::new()
            .set("addressBar", "sidebar")
            .set("newTabButtonPosition", "top");
        b.act(
            cx,
            Action::UpdateSettings {
                patch,
                from_sync: false,
            },
        );
        b.redraw(cx);
        b.settle_rows(cx);
        (Self { b, cx }, first, second)
    }

    fn order(&self) -> Vec<TabId> {
        self.state()
            .window(self.window.as_str())
            .map(|w| w.tab_ids.clone())
            .unwrap_or_default()
    }

    fn row(&mut self, tab: &TabId) -> Bounds<Pixels> {
        tab_row(&self.b, self.cx, tab)
    }

    fn chip(&mut self, tab: &TabId) -> Bounds<Pixels> {
        self.bounds(sel("split-pane", tab.as_str()))
            .unwrap_or_else(|| panic!("chip {tab:?}"))
    }

    fn bounds(&mut self, s: &'static str) -> Option<Bounds<Pixels>> {
        self.b.bounds(self.cx, s)
    }

    fn drag(&mut self) -> Drag {
        Drag(VisualTestContext::from_window(self.handle.into(), self.cx))
    }

    fn act_settle(&mut self, action: Action) {
        self.b.act(self.cx, action);
        self.b.redraw(self.cx);
        self.b.settle_rows(self.cx);
    }

    fn split(&mut self, panes: &[TabId]) -> &'static str {
        self.act_settle(Action::SplitTabs {
            tabs: panes.to_vec(),
            orientation: Orientation::Horizontal,
        });
        let id = self
            .state()
            .split_of(panes[0].as_str())
            .expect("split")
            .id
            .clone();
        sel("split-row", id.as_str())
    }

    fn group(&mut self, tabs: &[TabId]) -> GroupId {
        self.act_settle(Action::CreateGroup {
            tabs: tabs.to_vec(),
            name: "Work".into(),
        });
        self.group_id(&tabs[0]).expect("group")
    }

    fn panes(&self, tab: &TabId) -> Option<Vec<TabId>> {
        self.state().split_of(tab.as_str()).map(|s| s.tab_ids())
    }

    fn group_tabs(&self, tab: &TabId) -> Option<Vec<TabId>> {
        self.state()
            .group_of(tab.as_str())
            .map(|g| g.tab_ids.clone())
    }

    fn group_id(&self, tab: &TabId) -> Option<GroupId> {
        self.state().group_of(tab.as_str()).map(|g| g.id.clone())
    }

    fn spot(&self) -> Option<DropSpot> {
        with_drag(self.window.as_str(), |s| s.aim.spot.clone())
    }

    fn splits(&self) -> bool {
        matches!(self.spot(), Some(DropSpot::Split(..)))
    }

    fn groups(&self) -> bool {
        matches!(self.spot(), Some(DropSpot::Group(_)))
    }

    fn hold_drop_pts(
        &mut self,
        from: Point<Pixels>,
        by: Point<Pixels>,
        onto: Point<Pixels>,
        check: impl FnOnce(&mut VisualTestContext),
    ) {
        let mut d = self.drag();
        d.lift(from, by);
        d.rest(onto);
        check(&mut d.0);
        d.drop_at(onto + point(px(1.), px(0.)));
    }

    fn hold_drop(&mut self, from: &TabId, onto: &TabId) {
        let (start, target) = (self.row(from).center(), self.row(onto).center());
        let by = down(if start.y > target.y { -12. } else { 12. });
        self.hold_drop_pts(start, by, target, |_| {});
    }

    fn drag_pts(
        &mut self,
        from: Point<Pixels>,
        by: Point<Pixels>,
        to: Point<Pixels>,
        check: impl FnOnce(&mut Drag),
    ) {
        let mut d = self.drag();
        d.lift(from, by);
        d.glide(to);
        check(&mut d);
        d.drop_at(to);
    }

    fn start_hold(&mut self, from: &TabId, onto: &TabId) -> (Drag, Point<Pixels>) {
        let (start, target) = (self.row(from).center(), self.row(onto).center());
        let mut d = self.drag();
        d.lift(start, down(-12.));
        d.glide(target);
        (d, target)
    }

    fn step_frame(&mut self, ms: u64) {
        let dt = Duration::from_millis(ms);
        crate::sidebar::motion_clock::advance(dt);
        self.cx.executor().advance_clock(dt);
        self.b.redraw(self.cx);
    }

    fn begin_split_drag(&mut self, source: &TabId) -> Drag {
        let from = self.row(source).center();
        let mut d = self.drag();
        d.lift(from, down(14.));
        d.glide(from + down(23.));
        self.step_frame(160);
        d
    }

    fn advance_to_split(&mut self, target: &TabId) {
        self.step_frame(SPLIT_HOLD_DEBOUNCE_MS + 10);
        self.step_frame(STAGE_DELTA_MS + 10);
        assert!(with_drag(self.window.as_str(), |s| {
            matches!(&s.aim.spot, Some(DropSpot::Split(id, _)) if id == target)
        }));
    }
}

fn assert_child_group(h: &Hold<'_>, target: &TabId, parent: &GroupId, tabs: &[TabId]) -> GroupId {
    let state = h.state();
    let child = state.group_of(target.as_str()).expect("group");
    assert_eq!(
        (child.parent_id.as_ref(), child.tab_ids.as_slice()),
        (Some(parent), tabs)
    );
    child.id.clone()
}

#[gpui::test]
fn holding_tabs_groups_or_reorders_and_handles_active_and_pinned_rows(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (mut h, t) = Hold::open(cx, 4);
    let active = h.active();
    let (from, onto) = (h.row(&t[3]).center(), h.row(&t[1]).center());
    let win = h.window.as_str().to_owned();
    h.hold_drop_pts(from, down(12.), onto, |v| {
        assert!(v.debug_bounds("group-drop-ring").is_some());
        assert!(with_drag(&win, |s| s.aim.preview.is_none()));
    });
    let state = h.state();
    let group = state.group_of(t[1].as_str()).expect("grouped");
    assert_eq!(group.tab_ids, vec![t[1].clone(), t[3].clone()]);
    assert!(!group.collapsed && state.split_of(t[3].as_str()).is_none());
    let ord = h.order();
    assert!(at(&ord, &t[0]) < at(&ord, &t[1]) && at(&ord, &t[3]) < at(&ord, &t[2]));
    assert_eq!((at(&ord, &t[1]) + 1, h.active()), (at(&ord, &t[3]), active));

    let (mut h, t) = Hold::open(cx, 3);
    h.b.act(h.cx, Action::ActivateTab { tab: t[2].clone() });
    h.b.redraw(h.cx);
    h.hold_drop(&t[2], &t[0]);
    assert_eq!(h.group_tabs(&t[0]), Some(vec![t[0].clone(), t[2].clone()]));
    assert_eq!(h.active(), t[2]);

    let (mut h, t) = Hold::open(cx, 4);
    let (from, onto) = (h.row(&t[3]).center(), h.row(&t[1]).center());
    h.drag_pts(from, down(12.), onto, |d| {
        assert!(d.0.debug_bounds("group-drop-ring").is_none());
    });
    assert!(h.group_id(&t[3]).is_none() && h.group_id(&t[1]).is_none() && h.order() != t);

    let (mut h, t) = Hold::open(cx, 3);
    h.act_settle(Action::PinTabs {
        tabs: t[0..1].to_vec(),
        pin: Some(TabPin::Row),
    });
    h.hold_drop(&t[2], &t[0]);
    let state = h.state();
    let group = state.group_of(t[0].as_str()).expect("group");
    assert!(group.pinned && group.tab_ids == [t[0].clone(), t[2].clone()]);
}

#[gpui::test]
fn holding_with_splits_groups_whole_splits_or_opens_a_split(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (mut h, t) = Hold::open(cx, 4);
    let split_row = h.split(&t[2..4]);
    let (from, onto) = (
        h.bounds(split_row).expect("split").center(),
        h.row(&t[0]).center(),
    );
    h.hold_drop_pts(from, down(-12.), onto, |_| {});
    assert_eq!(
        h.group_tabs(&t[0]),
        Some(vec![t[0].clone(), t[2].clone(), t[3].clone()])
    );
    assert_eq!(h.panes(&t[2]), Some(t[2..4].to_vec()));

    let (mut h, t) = Hold::open(cx, 3);
    let split_row = h.split(&t[0..2]);
    let (from, onto) = (
        h.row(&t[2]).center(),
        h.bounds(split_row).expect("split").center(),
    );
    h.hold_drop_pts(from, down(-12.), onto, |v| {
        assert!(v.debug_bounds("group-drop-ring").is_some());
        assert!(v.debug_bounds("split-row-preview").is_none());
    });
    assert_eq!(
        (h.group_tabs(&t[0]), h.panes(&t[0])),
        (Some(t.clone()), Some(t[0..2].to_vec()))
    );

    let (mut h, t) = Hold::open(cx, 3);
    h.b.hold_makes(h.cx, "split");
    let (from, right) = (h.row(&t[2]).center(), right_side(h.row(&t[0])));
    let win = h.window.as_str().to_owned();
    h.hold_drop_pts(from, down(-12.), right, |v| {
        assert!(v.debug_bounds("group-drop-ring").is_none());
        assert!(with_drag(&win, |s| s.aim.preview.is_some()));
    });
    assert!(h.group_id(&t[0]).is_none());
    assert_eq!(h.panes(&t[0]), Some(vec![t[0].clone(), t[2].clone()]));
}

#[gpui::test]
fn dragging_pane_chips_reorders_or_pulls_panes_out_of_splits(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (mut h, t) = Hold::open(cx, 3);
    h.split(&t[0..2]);
    let (a, b) = (h.chip(&t[0]), h.chip(&t[1]));
    let win = h.window.as_str().to_owned();
    h.drag_pts(a.center(), point(px(14.), px(0.)), b.center(), |d| {
        assert!(d.0.debug_bounds("split-pane-room").is_some());
        assert!(d.0.debug_bounds(sel("split-pane", t[0].as_str())).is_none());
        let chip_w = with_drag(&win, |s| {
            s.grip.ghost.as_ref().and_then(|g| g.chip.map(|c| c.0))
        });
        assert_eq!(chip_w, Some(f32::from(a.size.width)));
    });
    assert_eq!(h.panes(&t[1]), Some(vec![t[1].clone(), t[0].clone()]));

    for (from_i, to_i, expected) in [(1, 1, [0, 1, 2]), (0, 2, [1, 2, 0])] {
        let (mut h, t) = Hold::open(cx, 3);
        h.split(&t);
        let (from, to) = (h.chip(&t[from_i]).center(), h.chip(&t[to_i]).center());
        h.drag_pts(from, point(px(14.), px(0.)), to, |_| {});
        assert_eq!(
            h.panes(&t[0]),
            Some(expected.map(|i| t[i].clone()).to_vec())
        );
    }

    for (split_end, drag_idx, check_room) in [(2, 0, true), (3, 1, false)] {
        let (mut h, t) = Hold::open(cx, 4);
        h.split(&t[0..split_end]);
        let (from, target) = (
            h.chip(&t[drag_idx]).center(),
            h.row(&t[3]).center() + down(8.),
        );
        h.drag_pts(from, down(14.), target, |d| {
            if check_room {
                assert!(d.0.debug_bounds("split-pane-room").is_some());
            }
        });
        assert!(h.panes(&t[drag_idx]).is_none());
        if split_end == 2 {
            assert!(h.panes(&t[1]).is_none());
        } else {
            assert_eq!(h.panes(&t[0]), Some(vec![t[0].clone(), t[2].clone()]));
        }
        let ord = h.order();
        assert_eq!(at(&ord, &t[3]) + 1, at(&ord, &t[drag_idx]));
    }
}

#[gpui::test]
fn dragging_or_holding_one_pane_chip_moves_only_that_pane(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (mut h, t) = Hold::open(cx, 4);
    let group = h.group(&t[0..2]);
    h.split(&t[2..4]);
    let (from, target) = (h.chip(&t[3]).center(), h.row(&t[1]).center() - down(8.));
    h.drag_pts(from, down(-14.), target, |_| {});
    assert_eq!(h.group_id(&t[3]), Some(group));
    assert!(h.group_id(&t[2]).is_none() && h.panes(&t[3]).is_none());

    let (mut h, t) = Hold::open(cx, 4);
    h.split(&t[1..4]);
    let (from, onto) = (h.chip(&t[3]).center(), h.row(&t[0]).center());
    h.hold_drop_pts(from, down(-14.), onto, |v| {
        assert!(v.debug_bounds("group-drop-ring").is_some());
    });
    assert_eq!(h.group_tabs(&t[0]), Some(vec![t[0].clone(), t[3].clone()]));
    assert_eq!(h.panes(&t[1]), Some(t[1..3].to_vec()));

    let (mut h, t) = Hold::open(cx, 3);
    h.split(&t[1..3]);
    let pane = h.chip(&t[1]).center();
    let first = h.order()[0].clone();
    let top = h.row(&first);
    let list_top = h
        .bounds("clear-divider")
        .map_or(top.origin.y, |d| d.origin.y);
    let target = point(top.center().x, list_top - px(4.));
    h.drag_pts(pane, down(-14.), target, |d| d.glide(target));
    let state = h.state();
    let is_tile = state
        .tab(t[1].as_str())
        .and_then(|tab| tab.pin.clone())
        .is_some_and(|p| p.is_tile());
    assert!(is_tile && state.split_of(t[2].as_str()).is_none());
    assert!(
        state
            .tab(t[2].as_str())
            .is_some_and(|tab| tab.pin.is_none())
    );
}

#[gpui::test]
fn clicking_and_option_dragging_a_pane_chip_follow_modifiers(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (mut h, t) = Hold::open(cx, 2);
    h.split(&t);
    h.b.act(h.cx, Action::ActivateTab { tab: t[1].clone() });
    h.b.redraw(h.cx);
    let a = h.chip(&t[0]).center();
    h.cx.executor().advance_clock(CLICK_REACH);
    let mut d = h.drag();
    d.lift(a, point(px(3.), px(0.)));
    d.drop_at(a + point(px(3.), px(0.)));
    assert_eq!((h.active(), h.panes(&t[0])), (t[0].clone(), Some(t)));
    assert!(crate::sidebar::drag::live_drag(h.window.as_str()).is_none());

    for one_tick in [false, true] {
        let (mut h, t) = Hold::open(cx, 4);
        let split_row = h.split(&t[0..2]);
        let (a, target) = (h.chip(&t[0]).center(), h.row(&t[3]).center() + down(8.));
        let mut d = h.drag();
        if one_tick {
            let sid = h.state().split_of(t[0].as_str()).expect("split").id.clone();
            let key = split_row_key(sid.as_str());
            let down_ev = MouseDownEvent {
                button: MouseButton::Left,
                position: a,
                modifiers: Modifiers::alt(),
                click_count: 1,
                first_mouse: false,
            };
            let move_ev = MouseMoveEvent {
                position: a + down(14.),
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::alt(),
            };
            d.0.update(|w, cx| {
                w.dispatch_event(PlatformInput::MouseDown(down_ev), cx);
                w.dispatch_event(PlatformInput::MouseMove(move_ev), cx);
            });
            assert_eq!(live_drag(h.window.as_str()), Some(key));
            d.0.run_until_parked();
        } else {
            d.0.simulate_mouse_down(a, MouseButton::Left, Modifiers::alt());
            d.0.run_until_parked();
            d.0.simulate_mouse_move(a + down(14.), MouseButton::Left, Modifiers::alt());
            d.0.run_until_parked();
        }
        d.glide(target);
        d.drop_at(target);
        if one_tick {
            assert!(h.bounds(split_row).is_some());
        }
        assert_eq!(h.panes(&t[0]), Some(t[0..2].to_vec()));
        let ord = h.order();
        assert!(at(&ord, &t[3]) < at(&ord, &t[0]) && at(&ord, &t[0]) + 1 == at(&ord, &t[1]));
    }

    let (mut h, t) = Hold::open(cx, 4);
    h.split(&t[0..2]);
    let a = h.chip(&t[0]).center();
    let mut d = h.drag();
    d.0.simulate_mouse_down(a, MouseButton::Left, Modifiers::alt());
    d.0.simulate_mouse_up(a, MouseButton::Left, Modifiers::alt());
    d.0.run_until_parked();
    let (a, target) = (h.chip(&t[0]).center(), h.row(&t[3]).center() + down(8.));
    d.lift(a, down(14.));
    d.glide(target);
    d.drop_at(target);
    assert!(h.panes(&t[0]).is_none());
}

#[gpui::test]
fn holding_a_tab_on_a_grouped_row_nests_across_sources_and_depths(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (mut h, t) = Hold::open(cx, 4);
    let parent = h.group(&t[0..2]);
    h.hold_drop(&t[3], &t[0]);
    let child_id = assert_child_group(&h, &t[0], &parent, &[t[0].clone(), t[3].clone()]);
    assert_ne!(child_id, parent);
    let state = h.state();
    assert!(!state.groups[&child_id].collapsed && h.group_id(&t[1]) == Some(parent.clone()));
    assert_eq!(
        state.groups[&parent].tab_ids,
        vec![t[0].clone(), t[3].clone(), t[1].clone()]
    );

    let (mut h, t) = Hold::open(cx, 4);
    let parent = h.group(&t[0..3]);
    h.hold_drop(&t[2], &t[0]);
    assert_child_group(&h, &t[0], &parent, &[t[0].clone(), t[2].clone()]);
    assert_eq!(h.group_id(&t[1]), Some(parent));

    let (mut h, t) = Hold::open(cx, 4);
    let (first, second) = (h.group(&t[0..2]), h.group(&t[2..4]));
    h.hold_drop(&t[3], &t[0]);
    assert_child_group(&h, &t[0], &first, &[t[0].clone(), t[3].clone()]);
    assert_eq!(h.state().groups[&second].tab_ids, vec![t[2].clone()]);

    let (mut h, t) = Hold::open(cx, 4);
    let parent = h.group(&t[0..3]);
    h.hold_drop(&t[1], &t[0]);
    let middle = h.group_id(&t[0]).expect("nested");
    assert_ne!(middle, parent);
    h.b.settle_rows(h.cx);
    h.hold_drop(&t[2], &t[0]);
    assert_child_group(&h, &t[0], &middle, &[t[0].clone(), t[2].clone()]);
    assert_eq!(h.state().groups[&middle].parent_id, Some(parent));

    let (mut h, t) = Hold::open(cx, 4);
    let parent = h.group(&t[0..2]);
    h.hold_drop(&t[3], &t[0]);
    let child = h.group_id(&t[0]).expect("nested");
    h.b.act(
        h.cx,
        Action::Ungroup {
            group: parent.clone(),
        },
    );
    let state = h.state();
    assert!(!state.groups.contains_key(&parent) && h.group_id(&t[1]).is_none());
    let kept = &state.groups[&child];
    assert_eq!(
        (&kept.parent_id, &kept.tab_ids),
        (&None, &vec![t[0].clone(), t[3].clone()])
    );
}

#[gpui::test]
fn holding_past_the_group_stage_hands_over_to_a_split_and_leaving_disarms_it(
    cx: &mut TestAppContext,
) {
    let _clock = SteppedClock::start();
    let (mut h, t) = Hold::open(cx, 3);
    let (from, right) = (h.row(&t[2]).center(), right_side(h.row(&t[0])));
    let mut d = h.drag();
    d.lift(from, down(-12.));
    d.rest(right);
    assert!(d.0.debug_bounds("group-drop-ring").is_some());
    d.hold_split(right);
    let (preview, ring) = with_drag(h.window.as_str(), |s| {
        (
            s.aim.preview.as_ref().map(|p| p.tab.clone()),
            s.aim.group_preview.as_ref().map(|p| p.shown.target_value()),
        )
    });
    assert_eq!((preview, ring), (Some(t[0].clone()), Some(0.0)));
    d.drop_at(right + point(px(2.), px(0.)));
    assert!(h.group_id(&t[0]).is_none());
    assert_eq!(h.panes(&t[0]), Some(vec![t[0].clone(), t[2].clone()]));

    let (mut h, t) = Hold::open(cx, 3);
    let onto = h.row(&t[0]);
    let (mut d, center) = h.start_hold(&t[2], &t[0]);
    d.wait(center, SPLIT_HOLD_DEBOUNCE_MS + 40, 1.0);
    d.hold_split(center);
    assert!(h.splits());
    let off = point(onto.center().x, onto.origin.y + px(3.));
    d.glide(off);
    assert!(!h.splits() && !h.groups());
    d.drop_at(off);
    assert!(h.panes(&t[2]).is_none() && h.group_id(&t[2]).is_none());
}

#[gpui::test]
fn the_owners_hold_under_a_split_or_pinned_rows_makes_a_group(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for pinned in [false, true] {
        let (mut h, t) = Hold::open(cx, 6);
        h.split(&t[1..3]);
        if pinned {
            h.act_settle(Action::PinTabs {
                tabs: t[0..3].to_vec(),
                pin: Some(TabPin::Row),
            });
        }
        h.act_settle(Action::ActivateTab { tab: t[5].clone() });
        let (from, onto) = (h.row(&t[3]).center(), h.row(&t[4]).center());
        let mut d = h.drag();
        d.lift(from, down(12.));
        d.glide(onto);
        let held = h.spot();
        for _ in 0..12 {
            h.step_frame(16);
        }
        let at = h.row(&t[4]).center();
        d.glide(at);
        d.rest(at);
        assert!(h.groups(), "pinned={pinned}, before rest: {held:?}");
        d.drop_at(at + point(px(1.), px(0.)));
        assert_eq!(h.group_tabs(&t[4]), Some(vec![t[4].clone(), t[3].clone()]));
    }
}

#[gpui::test]
fn trackpad_slip_creep_and_pinned_group_tail_drops_work(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (mut h, t) = Hold::open(cx, 4);
    let (from, onto) = (h.row(&t[3]).center(), h.row(&t[1]));
    let mut d = h.drag();
    d.lift(from, down(12.));
    d.rest(onto.center());
    assert!(d.0.debug_bounds("group-drop-ring").is_some());
    let slipped = point(onto.center().x, onto.origin.y + onto.size.height * 0.82);
    d.move_to(slipped);
    d.drop_at(slipped);
    assert_eq!(h.group_tabs(&t[1]), Some(vec![t[1].clone(), t[3].clone()]));

    let (mut h, t) = Hold::open(cx, 5);
    let (from, next) = (h.row(&t[1]).center(), h.row(&t[2]).center());
    let mut d = h.drag();
    d.creep_from(from, next);
    d.rest(next);
    assert!(h.groups());
    d.drop_at(next + point(px(1.), px(0.)));
    assert_eq!(h.group_tabs(&t[2]), Some(vec![t[2].clone(), t[1].clone()]));

    let (mut h, t) = Hold::open(cx, 5);
    let before = h.order();
    let from = h.row(&t[1]);
    let inside = from.center() + down(f32::from(from.size.height) * 0.45);
    let mut d = h.drag();
    d.creep_from(from.center(), inside);
    d.rest(inside);
    assert!(d.0.debug_bounds("group-drop-ring").is_none());
    d.drop_at(inside + point(px(1.), px(0.)));
    assert!(h.group_id(&t[1]).is_none() && h.order() == before);

    let (mut h, t) = Hold::open(cx, 5);
    h.act_settle(Action::GroupTabs {
        tabs: t[0..2].to_vec(),
        name: "Pinned".into(),
        pinned: true,
    });
    let group = h.group_id(&t[0]).expect("pinned");
    assert!(h.state().groups[&group].pinned);
    let (last, from) = (h.row(&t[1]), h.row(&t[4]).center());
    let under = point(last.center().x, last.bottom() + px(6.));
    let mut d = h.drag();
    d.creep_from(from, under);
    d.glide(under);
    let spot = h.spot();
    d.drop_at(under);
    assert_eq!(spot, Some(DropSpot::AfterRow(t[1].clone())));
    assert_eq!(h.group_id(&t[4]), Some(group.clone()));
    assert_eq!(
        h.state().groups[&group].tab_ids,
        vec![t[0].clone(), t[1].clone(), t[4].clone()]
    );
}

#[gpui::test]
fn a_held_rows_new_group_draws_its_last_frame_unclipped_with_no_more_input(
    cx: &mut TestAppContext,
) {
    let _clock = SteppedClock::start();
    let (mut h, t) = Hold::open(cx, 5);
    h.act_settle(Action::ActivateTab { tab: t[4].clone() });
    super::support::outlast_page_focus_wait(h.cx);
    let frames = |h: &mut Hold<'_>, n: usize| {
        for _ in 0..n {
            crate::sidebar::motion_clock::advance(Duration::from_millis(16));
            h.cx.executor().advance_clock(Duration::from_millis(16));
            h.cx.update_window(h.handle.into(), |_, w, cx| w.simulate_next_frame(cx))
                .expect("open");
            h.cx.run_until_parked();
        }
    };
    frames(&mut h, 4);
    h.hold_drop(&t[4], &t[1]);
    assert_eq!(h.group_tabs(&t[1]), Some(vec![t[1].clone(), t[4].clone()]));
    frames(&mut h, 60);
    let held = h.row(&t[4]);
    let drawn =
        h.cx.update_window(h.handle.into(), |_, w, _| {
            let s = w.scale_factor();
            w.painted_quads()
                .into_iter()
                .filter_map(|q| {
                    let (b, m) = (q.bounds, q.content_mask.bounds);
                    let top = px(b.origin.y.0 / s);
                    let bot = px((b.origin.y.0 + b.size.height.0) / s);
                    let mask = px((m.origin.y.0 + m.size.height.0) / s);
                    (top >= held.top() - px(0.5) && bot <= held.bottom() + px(0.5))
                        .then(|| bot.min(mask))
                })
                .reduce(Pixels::max)
        })
        .expect("open");
    assert!(
        drawn.is_some_and(|e| e >= held.bottom() - px(2.)),
        "{held:?} clipped at {drawn:?}"
    );
}

#[gpui::test]
fn holding_on_a_row_reaches_group_then_split_across_pointer_behaviors(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for mode in ["moving", "still", "idle"] {
        let (mut h, t) = Hold::open(cx, 3);
        let (mut d, on) = h.start_hold(&t[2], &t[0]);
        match mode {
            "moving" => d.wander(on, SPLIT_HOLD_DEBOUNCE_MS + 60),
            "still" => d.wait(on, SPLIT_HOLD_DEBOUNCE_MS + 40, 1.0),
            "idle" => d.idle(SPLIT_HOLD_DEBOUNCE_MS + 40),
            _ => unreachable!(),
        }
        assert!(h.groups(), "{mode}: {:?}", h.spot());
        match mode {
            "moving" => d.wander(on, SPLIT_STAGE_DEBOUNCE_MS),
            "still" => d.hold_split(on),
            "idle" => d.idle(STAGE_DELTA_MS + 40),
            _ => unreachable!(),
        }
        assert!(h.splits(), "{mode}: {:?}", h.spot());
        d.drop_at(on);
        if mode == "moving" {
            assert_eq!(h.panes(&t[0]).map(|p| p.len()), Some(2));
        }
    }

    let (mut h, t) = Hold::open(cx, 3);
    let (mut d, on) = h.start_hold(&t[2], &t[0]);
    d.wander(on, SPLIT_STAGE_DEBOUNCE_MS + 60);
    assert!(h.splits());
    for step in 0..6 {
        d.wait(on, 250, 1.0 + (step % 2) as f32);
        for _ in 0..4 {
            h.step_frame(16);
        }
        assert!(h.splits(), "{:?}", h.spot());
    }
    d.drop_at(on);

    let (mut h, t) = Hold::open(cx, 4);
    let away = h.row(&t[2]);
    let away = point(away.center().x, away.origin.y + px(2.));
    let (mut d, on) = h.start_hold(&t[3], &t[0]);
    d.wander(on, SPLIT_STAGE_DEBOUNCE_MS + 60);
    assert!(h.splits());
    d.glide(away);
    assert!(!h.splits() && !h.groups());
    d.glide(on);
    assert!(!h.splits() && !h.groups());
    d.wait(on, SPLIT_HOLD_DEBOUNCE_MS + 40, 1.0);
    assert!(h.groups());
    d.drop_at(on);
}

#[gpui::test]
fn split_drag_aim_preview_and_drag_out_preserve_first_row_geometry(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();

    let (mut h, target, source) = Hold::split_drag(cx);
    let mut d = h.begin_split_drag(&source);
    let new_tab = h.bounds("new-tab-row").expect("New Tab").center();
    let at = h.row(&target).center();
    d.glide(new_tab);
    h.step_frame(SPLIT_STAGE_DEBOUNCE_MS + 10);
    assert!(!h.groups() && !h.splits());
    let at = point(at.x, h.row(&target).center().y);
    d.glide(at);
    h.advance_to_split(&target);
    d.drop_at(at);
    assert!(h.panes(&target).is_some());

    let (mut h, target, source) = Hold::split_drag(cx);
    let target_row = h.row(&target);
    let top = target_row.top();
    let mut d = h.begin_split_drag(&source);
    let at = right_side(target_row);
    d.glide(at);
    h.advance_to_split(&target);
    h.step_frame(160);
    let preview_top = h.row(&target).top();
    d.drop_at(at);
    let sid = h
        .state()
        .split_of(target.as_str())
        .expect("split")
        .id
        .clone();
    let landed = h.bounds(sel("split-row", sid.as_str())).expect("split row");
    assert_eq!((preview_top, landed.top()), (top, top));
    assert!(h.bounds("sidebar-list-end-gap").is_none());

    let (mut h, first, second) = Hold::split_drag(cx);
    let split_key = h.split(&[first.clone(), second.clone()]);
    let new_tab_top = h.bounds("new-tab-row").expect("New Tab").top();
    let top = h.bounds(split_key).expect("split row").top();
    let from = h.chip(&first).center();
    let mut d = h.drag();
    d.lift(from, down(14.));
    let at = point(from.x, top + px(80.));
    d.glide(at);
    h.step_frame(160);
    let held = (
        h.bounds("new-tab-row").expect("New Tab").top(),
        h.bounds(split_key).expect("split row").top(),
    );
    let gap = h.bounds("sidebar-list-end-gap");
    d.drop_at(at);
    assert_eq!(held, (new_tab_top, top));
    let min_gap = top + crate::scale::px(ardia_theme::layout::sidebar::row_height());
    assert!(gap.is_some_and(|g| g.top() >= min_gap));
    assert!(h.row(&second).top() == top && h.panes(&first).is_none());
}

#[gpui::test]
fn a_tab_held_on_a_profile_dot_switches_once_the_motion_clock_catches_up(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (mut h, t) = Hold::open(cx, 2);
    let home = h.profile();
    h.act_settle(Action::CreateProfile {
        name: "Work".into(),
        color: Some(ardia_theme::ProfileColor::Green),
        icon: None,
    });
    let work = h
        .state()
        .profile_order
        .iter()
        .find(|p| **p != home)
        .cloned()
        .expect("the work profile");
    let (host, window) = (h.host.clone(), h.window.clone());
    let shown = || {
        host.store()
            .snapshot()
            .window(window.as_str())
            .expect("window")
            .profile_id
            .clone()
    };
    let dot = h
        .bounds(dot_selector(&work))
        .expect("the work dot")
        .center();
    let from = h.row(&t[1]).center();
    let hold = Duration::from_millis(PROFILE_HOLD_DEBOUNCE_MS + 40);
    let haptics = || {
        host.calls()
            .iter()
            .filter(|call| **call == crate::mock::HostCall::HapticAlignment)
            .count()
    };
    let (direct_before, switches_before) =
        (haptics(), crate::primitives::haptics::space_switch_ticks());
    let mut d = h.drag();
    d.lift(from, down(12.));
    d.glide(dot);
    d.0.executor().advance_clock(hold);
    d.0.run_until_parked();
    assert_eq!(
        shown(),
        home,
        "the hold's timer firing before the motion clock moves leaves the profile alone"
    );
    let mut d = h.drag();
    d.pass(PROFILE_HOLD_DEBOUNCE_MS + 40);
    assert_eq!(
        shown(),
        work,
        "the hold keeps waiting and switches once the motion clock reaches it"
    );
    d.drop_at(dot);
    assert_eq!(
        haptics(),
        direct_before,
        "the hold leaves the tick to the window's Space switch"
    );
    assert_eq!(
        crate::primitives::haptics::space_switch_ticks() - switches_before,
        1,
        "a held tab switching Spaces ticks the trackpad once"
    );
}
