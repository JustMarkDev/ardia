use std::ops::Deref;
use std::time::Duration;

use ardia_state::actions::GroupPatch;
use ardia_state::model::TabPin;
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, GroupId, ProfileId, TabId};
use gpui::{
    Bounds, Modifiers, MouseButton, Pixels, Point, ScrollDelta, ScrollEvent, TestAppContext,
    VisualTestContext, point, px,
};

use super::support::{Browser, SteppedClock, release, tab_row};
use crate::UiHost;
use crate::sidebar::drag::{self, DropSpot, Edge};
use crate::sidebar::{group_list, motion_clock, pager};

const FRAME: Duration = Duration::from_millis(16);

fn tick(cx: &mut TestAppContext, by: Duration) {
    assert!(motion_clock::stepped());
    motion_clock::advance(by);
    cx.executor().advance_clock(by);
}

fn drag_over(v: &mut VisualTestContext, at: Point<Pixels>, steps: usize) {
    for _ in 0..steps {
        v.simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
        v.run_until_parked();
    }
}

struct Side(Browser);

impl Deref for Side {
    type Target = Browser;
    fn deref(&self) -> &Browser {
        &self.0
    }
}

impl Side {
    fn open(cx: &mut TestAppContext) -> Self {
        for w in cx.update(|cx| cx.windows()) {
            let _ = w.update(cx, |_, w, _| w.remove_window());
        }
        cx.run_until_parked();
        Self(Browser::open(cx))
    }

    fn tab(&self, cx: &mut TestAppContext, host: &str) -> TabId {
        self.new_tab(cx, &format!("https://{host}.test/"))
    }

    fn tabs<const N: usize>(&self, cx: &mut TestAppContext, hosts: [&str; N]) -> [TabId; N] {
        hosts.map(|h| self.tab(cx, h))
    }

    fn row(&self, cx: &mut TestAppContext, tab: &TabId) -> Bounds<Pixels> {
        tab_row(&self.0, cx, tab)
    }

    fn settle(&self, cx: &mut TestAppContext) {
        self.redraw(cx);
        self.settle_rows(cx);
    }

    fn next_frames(&self, cx: &mut TestAppContext, for_ms: u64) -> usize {
        let mut delivered = 0;
        for _ in 0..for_ms.div_ceil(FRAME.as_millis() as u64) {
            tick(cx, FRAME);
            delivered += self.update(cx, |_, w, cx| w.simulate_next_frame(cx));
            self.visual(cx).run_until_parked();
        }
        delivered
    }

    fn bounds_opt(
        &self,
        cx: &mut TestAppContext,
        prefix: &str,
        id: &str,
    ) -> Option<Bounds<Pixels>> {
        let mut v = self.visual(cx);
        v.run_until_parked();
        v.update(|w, _| w.debug_bounds(&format!("{prefix}:{id}")))
    }

    fn bounds_of(&self, cx: &mut TestAppContext, prefix: &str, id: &str) -> Bounds<Pixels> {
        self.bounds_opt(cx, prefix, id)
            .unwrap_or_else(|| panic!("{prefix}:{id}"))
    }

    fn set(&self, cx: &mut TestAppContext, patch: SettingsPatch) {
        self.act(
            cx,
            Action::UpdateSettings {
                patch,
                from_sync: false,
            },
        );
    }

    fn group(&self, cx: &mut TestAppContext, tabs: &[&TabId], name: &str) -> GroupId {
        let tabs_vec = tabs.iter().map(|t| (*t).clone()).collect();
        self.create_group(cx, tabs_vec, name);
        self.redraw(cx);
        self.state()
            .group_of(tabs[0].as_str())
            .expect("group")
            .id
            .clone()
    }

    fn pin(&self, cx: &mut TestAppContext, tab: &TabId, pin: TabPin) {
        self.set_pin(cx, tab, Some(pin));
    }

    fn patch_group(&self, cx: &mut TestAppContext, group: &GroupId, patch: GroupPatch) {
        self.act(
            cx,
            Action::UpdateGroup {
                group: group.clone(),
                patch,
            },
        );
    }

    fn pin_new(&self, cx: &mut TestAppContext, host: &str, pin: TabPin) -> TabId {
        let tab = self.tab(cx, host);
        self.pin(cx, &tab, pin);
        tab
    }

    fn split(&self, cx: &mut TestAppContext, tabs: &[&TabId]) -> String {
        let tabs_vec = tabs.iter().map(|t| (*t).clone()).collect();
        let orientation = ardia_state::model::Orientation::Horizontal;
        self.act(
            cx,
            Action::SplitTabs {
                tabs: tabs_vec,
                orientation,
            },
        );
        self.settle(cx);
        self.state()
            .split_of(tabs[0].as_str())
            .expect("split")
            .id
            .to_string()
    }

    fn order(&self) -> Vec<TabId> {
        self.state()
            .window(self.window.as_str())
            .map(|w| w.tab_ids.clone())
            .unwrap_or_default()
    }

    fn work_profile(&self, cx: &mut TestAppContext) -> ProfileId {
        let color = Some(ardia_theme::ProfileColor::Green);
        self.act(
            cx,
            Action::CreateProfile {
                name: "Work".into(),
                color,
                icon: None,
            },
        );
        let home = self.profile();
        self.state()
            .profile_order
            .iter()
            .find(|p| **p != home)
            .cloned()
            .expect("work")
    }

    fn switch_to(&self, cx: &mut TestAppContext, profile: &ProfileId) {
        self.switch_profile(cx, profile);
    }

    fn page_to(&self, profile: &ProfileId) {
        let idx = self
            .state()
            .profile_order
            .iter()
            .position(|p| p == profile)
            .expect("listed");
        pager::with_pager(self.window.as_str(), |p| {
            p.page_to(profile, idx, motion_clock::now(), true)
        });
        self.host.dispatch(Action::SwitchProfile {
            window: self.window.clone(),
            profile: profile.clone(),
        });
    }

    fn wait_paging(&self, cx: &mut TestAppContext) {
        let win = self.window.as_str().to_owned();
        let mut left = Duration::from_secs(3).as_millis() / FRAME.as_millis();
        while pager::paging(&win) {
            assert!(left > 0, "pager never came to rest");
            left -= 1;
            tick(cx, FRAME);
            self.update(cx, |_, w, _| w.refresh());
            self.visual(cx).run_until_parked();
        }
        self.next_frames(cx, 100);
    }

    fn with_work<R>(
        &self,
        cx: &mut TestAppContext,
        populate: impl FnOnce(&Self, &mut TestAppContext) -> R,
    ) -> (ProfileId, R) {
        let home = self.profile();
        let work = self.work_profile(cx);
        self.switch_to(cx, &work);
        let out = populate(self, cx);
        self.switch_to(cx, &home);
        self.redraw(cx);
        self.wait_paging(cx);
        (work, out)
    }

    fn start_drag(
        &self,
        cx: &mut TestAppContext,
        from: Point<Pixels>,
        delta: Point<Pixels>,
    ) -> VisualTestContext {
        let mut v = self.visual(cx);
        v.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        v.simulate_mouse_move(from + delta, MouseButton::Left, Modifiers::none());
        v.run_until_parked();
        v
    }

    fn drag_row_to(
        &self,
        cx: &mut TestAppContext,
        tab: &TabId,
        at: Point<Pixels>,
    ) -> VisualTestContext {
        let from = self.row(cx, tab).center();
        let mut v = self.start_drag(cx, from, point(px(0.), px(12.)));
        drag_over(&mut v, at, 3);
        v
    }

    fn drag_state(&self) -> drag::ActiveDrag {
        drag::with_drag(self.window.as_str(), |s| Some(s.clone())).expect("active drag")
    }

    fn drag_and_drop_in_work(
        &self,
        cx: &mut TestAppContext,
        from: Point<Pixels>,
        work: &ProfileId,
        target: impl FnOnce(&Self, &mut TestAppContext) -> Point<Pixels>,
    ) -> Option<DropSpot> {
        let _v = self.start_drag(cx, from, point(px(0.), px(12.)));
        self.page_to(work);
        self.wait_paging(cx);
        let at = target(self, cx);
        let mut v = self.visual(cx);
        drag_over(&mut v, at, 3);
        let spot = self.drag_state().aim.spot;
        release(&mut v, at);
        spot
    }

    fn scroll(&self, cx: &mut TestAppContext, at: Point<Pixels>, dy: f32, steps: usize) {
        let mut v = self.visual(cx);
        let delta = ScrollDelta::Pixels(point(px(0.), px(dy)));
        for _ in 0..steps {
            v.simulate_event(ScrollEvent {
                position: at,
                delta,
                ..Default::default()
            });
            v.run_until_parked();
        }
    }

    fn assert_tile_in(&self, tab: &TabId, profile: &ProfileId) {
        let s = self.state();
        let t = s.tab(tab.as_str()).expect("tab");
        assert!(&t.profile_id == profile && t.pin.as_ref().is_some_and(TabPin::is_tile));
    }
}

#[gpui::test]
fn group_chevron_turns_all_the_way_on_plain_frames(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let chevron = |g: &GroupId| group_list::CHEVRON_DRAWN.with(|d| d.borrow().get(g).copied());
    for clicked in [true, false] {
        let b = Side::open(cx);
        let g1 = b.tab(cx, "g1");
        let g = if clicked {
            let g2 = b.tab(cx, "g2");
            b.group(cx, &[&g1, &g2], "G")
        } else {
            b.group(cx, &[&g1], "G")
        };
        let patch = GroupPatch {
            icon: Some(Some("🚀".into())),
            ..Default::default()
        };
        b.patch_group(cx, &g, patch);
        if clicked {
            b.tab(cx, "outside");
        } else {
            b.activate_tab(cx, &g1);
        }
        b.settle(cx);

        let at = b.drawn(cx, "group-header").center();
        let mut v = b.visual(cx);
        v.simulate_mouse_move(at, None, Modifiers::none());
        v.run_until_parked();
        super::support::outlast_page_focus_wait(cx);
        b.next_frames(cx, 200);
        assert_eq!(chevron(&g), Some(1.0));

        if clicked {
            let mut v = b.visual(cx);
            v.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
            release(&mut v, at);
            assert!(b.state().groups[&g].collapsed && b.next_frames(cx, 400) > 0);
        } else {
            let patch = GroupPatch {
                collapsed: Some(true),
                ..Default::default()
            };
            b.patch_group(cx, &g, patch);
            assert!(b.state().groups[&g].collapsed);
            b.next_frames(cx, 400);
        }
        assert_eq!(chevron(&g), Some(0.0));
    }
}

#[gpui::test]
fn split_rows_over_top_apps_full_split_limit_and_scrolled_selected_pill(cx: &mut TestAppContext) {
    let b = Side::open(cx);
    b.set(cx, SettingsPatch::new().set("addressBar", "sidebar"));
    let tile = b.pin_new(cx, "tile", TabPin::TILE);
    b.pin_new(cx, "row", TabPin::Row);
    let [t1, t2] = b.tabs(cx, ["a", "b"]);
    let id = b.split(cx, &[&t1, &t2]);
    let before = b.order();
    let from = b.bounds_of(cx, "split-row", &id).center();
    let over = b.bounds_of(cx, "tile", tile.as_str());
    let at = point(over.right() - px(3.), over.center().y);
    let mut v = b.start_drag(cx, from, point(px(0.), px(-12.)));
    drag_over(&mut v, at, 3);
    let d = b.drag_state();
    assert_eq!((d.aim.spot, d.aim.gap), (None, None));
    release(&mut v, at);
    let s = b.state();
    assert!(s.tab(t1.as_str()).unwrap().pin.is_none() && s.tab(t2.as_str()).unwrap().pin.is_none());
    assert!(b.order() == before && s.split_of(t1.as_str()).is_some());

    let _clock = SteppedClock::start();
    let b = Side::open(cx);
    b.hold_makes(cx, "split");
    let [t1, t2, c, d] = b.tabs(cx, ["a", "b", "c", "d"]);
    b.split(cx, &[&t1, &t2, &c]);
    b.pin(cx, &c, TabPin::Row);
    b.settle(cx);
    let (from, onto) = (b.row(cx, &d).center(), b.row(cx, &c));
    let toasts = |b: &Side| {
        b.state()
            .window(b.window.as_str())
            .map_or(0, |w| w.chrome.toasts.len())
    };
    let before = toasts(&b);
    let target = point(onto.origin.x + onto.size.width * 0.25, onto.center().y);
    let mut v = b.start_drag(cx, from, point(px(0.), px(12.)));
    drag_over(&mut v, target, 2);
    let hold = Duration::from_millis(drag::SPLIT_HOLD_DEBOUNCE_MS + 40);
    motion_clock::advance(hold);
    v.executor().advance_clock(hold);
    drag_over(&mut v, target + point(px(1.), px(0.)), 1);
    let ds = b.drag_state();
    assert!(matches!(ds.aim.spot, Some(DropSpot::Split(..))) && ds.aim.preview.is_none());
    release(&mut v, target + point(px(1.), px(0.)));
    assert!(b.state().split_of(d.as_str()).is_none() && toasts(&b) == before + 1);

    let b = Side::open(cx);
    for i in 0..200 {
        let tab = ardia_state::NewTab {
            url: Some(format!("https://t{i}.test/")),
            background: true,
            ..Default::default()
        };
        b.host
            .store()
            .dispatch(Action::NewTab {
                window: b.window.clone(),
                tab,
            })
            .expect("tab");
    }
    let [t1, t2, c] = b.tabs(cx, ["a", "b", "c"]);
    b.split(cx, &[&t1, &t2, &c]);
    for t in [&t1, &t2] {
        b.pin(cx, t, TabPin::Row);
    }
    b.activate_tab(cx, &c);
    b.settle(cx);
    let list = b.drawn(cx, "sidebar-list");
    b.scroll(cx, list.center(), -1500., 4);
    b.scroll(cx, list.center(), 1500., 2);
    b.next_frames(cx, crate::sidebar::selected_pill::SETTLE_MS + 350);
    assert!(b.bounds(cx, "selected-row-pill").expect("pill").center().y > list.center().y);
}

#[gpui::test]
fn a_group_header_scrolled_far_out_of_the_list_lets_its_hover_go(cx: &mut TestAppContext) {
    let b = Side::open(cx);
    let [g1, g2] = b.tabs(cx, ["g1", "g2"]);
    let g = b.group(cx, &[&g1, &g2], "G");
    let before = b.order().first().cloned();
    b.act(
        cx,
        Action::MoveTabs {
            tabs: vec![g1.clone(), g2.clone()],
            window: b.window.clone(),
            before,
        },
    );
    for i in 0..200 {
        b.tab(cx, &format!("t{i}"));
    }
    let outside = b
        .order()
        .into_iter()
        .find(|t| *t != g1 && *t != g2)
        .expect("outside");
    b.activate_tab(cx, &outside);
    b.settle(cx);
    let header = b.drawn(cx, "group-header");
    let key = group_list::header_hover_key(g.as_str());
    let hovered = |cx: &mut TestAppContext| {
        b.visual(cx)
            .update(|w, cx| group_list::motion::group_ui(w, cx).innermost(&key))
    };
    let mut v = b.visual(cx);
    v.simulate_mouse_move(header.center(), None, Modifiers::none());
    v.run_until_parked();
    assert!(hovered(cx));
    b.scroll(cx, header.center(), -1500., 4);
    assert_eq!(b.bounds(cx, "group-header"), None);
    b.scroll(cx, header.center() + point(px(0.), px(200.)), 1500., 4);
    assert!(b.bounds(cx, "group-header") == Some(header) && !hovered(cx));
}

#[gpui::test]
fn sidebar_edge_arming_paging_and_top_apps_drop_across_profiles(cx: &mut TestAppContext) {
    let edge_pt = |r: Bounds<Pixels>| point(r.right() - px(3.), r.center().y);
    {
        let _clock = SteppedClock::start();
        let b = Side::open(cx);
        b.set(cx, SettingsPatch::new().set("addressBar", "sidebar"));
        let home_tile = b.pin_new(cx, "home-tile", TabPin::TILE);
        let d = b.tab(cx, "d");
        b.tab(cx, "e");
        let (work, ()) = b.with_work(cx, |b, cx| {
            b.pin_new(cx, "work-tile", TabPin::TILE);
            b.tab(cx, "w-list");
        });
        let resting = edge_pt(b.bounds_of(cx, "tile", home_tile.as_str()));
        let _v = b.drag_row_to(cx, &d, resting);
        assert_eq!(b.drag_state().profiles.edge.edge(), None);
        b.page_to(&work);
        b.wait_paging(cx);
        let ds = b.drag_state();
        assert!(matches!(
            (ds.aim.spot, ds.aim.over_tiles),
            (Some(DropSpot::Tile(_)), true)
        ));
        release(&mut b.visual(cx), resting);
        b.assert_tile_in(&d, &work);

        let b = Side::open(cx);
        b.pin_new(cx, "home-tile", TabPin::TILE);
        let [d, e] = b.tabs(cx, ["d", "e"]);
        let (work, ()) = b.with_work(cx, |b, cx| {
            b.tab(cx, "w-list");
        });
        let at_edge = edge_pt(b.row(cx, &e));
        let _v = b.drag_row_to(cx, &d, at_edge);
        assert_eq!(b.drag_state().profiles.edge.edge(), Some(Edge::Right));
        b.next_frames(cx, drag::EDGE_HOLD_DEBOUNCE_MS + 200);
        assert_eq!(b.profile(), work);
        release(&mut b.visual(cx), at_edge);

        let b = Side::open(cx);
        b.set(cx, SettingsPatch::new().set("addressBar", "sidebar"));
        let home_tile = b.pin_new(cx, "home-tile", TabPin::TILE);
        let d = b.tab(cx, "d");
        for i in 0..8 {
            b.tab(cx, &format!("home-{i}"));
        }
        let (work, low_tile) = b.with_work(cx, |b, cx| {
            let tiles: Vec<_> = (0..12)
                .map(|i| b.pin_new(cx, &format!("work-tile-{i}"), TabPin::TILE))
                .collect();
            b.tab(cx, "w-list");
            b.redraw(cx);
            b.wait_paging(cx);
            tiles
                .iter()
                .filter_map(|t| b.bounds_opt(cx, "tile", t.as_str()))
                .max_by(|a, b| {
                    (a.bottom(), a.right())
                        .partial_cmp(&(b.bottom(), b.right()))
                        .expect("finite")
                })
                .expect("work tile")
        });
        let home_grid = b.bounds_of(cx, "tile", home_tile.as_str());
        let resting = edge_pt(low_tile);
        assert!(resting.y > home_grid.bottom() + px(40.));
        let _v = b.drag_row_to(cx, &d, resting);
        let ds = b.drag_state();
        assert_eq!(
            (ds.profiles.edge.edge(), ds.aim.over_tiles),
            (Some(Edge::Right), false)
        );
        b.page_to(&work);
        b.wait_paging(cx);
        let ds = b.drag_state();
        assert_eq!((ds.profiles.edge.edge(), ds.aim.over_tiles), (None, true));
        b.next_frames(cx, drag::EDGE_HOLD_DEBOUNCE_MS + 200);
        assert_eq!(b.profile(), work);
        release(&mut b.visual(cx), resting);
        b.assert_tile_in(&d, &work);
    }

    let b = Side::open(cx);
    let [d, _] = b.tabs(cx, ["d", "e"]);
    b.work_profile(cx);
    b.settle(cx);
    let from = b.row(cx, &d).center();
    assert!(f32::from(b.bounds(cx, "sidebar-list").expect("list").left()) < drag::EDGE_REACH);
    let mut v = b.start_drag(cx, from, point(px(0.), px(12.)));
    for (x, want) in [(-400., None), (-10., Some(Edge::Left)), (-400., None)] {
        drag_over(&mut v, point(px(x), from.y), 3);
        assert_eq!(b.drag_state().profiles.edge.edge(), want, "x={x}");
    }
    release(&mut v, from);
}

#[gpui::test]
fn cross_profile_group_and_folded_group_drops(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for pinned in [false, true] {
        let b = Side::open(cx);
        let [t1, t2, _] = b.tabs(cx, ["a", "b", "home-list"]);
        b.group(cx, &[&t1, &t2], "Trip");
        let (work, ([p1, p2], [w1, w2, w3])) = b.with_work(cx, |b, cx| {
            (
                [
                    b.pin_new(cx, "p1", TabPin::Row),
                    b.pin_new(cx, "p2", TabPin::Row),
                ],
                b.tabs(cx, ["w1", "w2", "w3"]),
            )
        });
        let header = b.drawn(cx, "group-header").center();
        let target = if pinned { &p2 } else { &w3 };
        let aimed = b.drag_and_drop_in_work(cx, header, &work, |b, cx| {
            let row = b.row(cx, target);
            point(row.center().x, row.top() + px(3.))
        });
        b.next_frames(cx, 400);
        assert!(aimed.is_some());
        let s = b.state();
        let moved = s.group_of(t1.as_str()).expect("grouped");
        assert!(moved.profile_id == work && moved.pinned == pinned);
        let wo: Vec<_> = b
            .order()
            .into_iter()
            .filter(|t| s.tab(t.as_str()).is_some_and(|t| t.profile_id == work))
            .collect();
        let want = if pinned {
            vec![p1, t1, t2, p2]
        } else {
            vec![w1, w2, t1, t2, w3]
        };
        let i = wo.iter().position(|t| *t == want[0]).expect("anchor");
        let slice = if pinned { &wo[i..i + 4] } else { &wo[i..] };
        assert_eq!(slice, want.as_slice());
    }

    let b = Side::open(cx);
    let [d, _] = b.tabs(cx, ["d", "e"]);
    let (work, g) = b.with_work(cx, |b, cx| {
        let [w1, w2] = b.tabs(cx, ["w1", "w2"]);
        let g = b.group(cx, &[&w1, &w2], "W");
        let patch = GroupPatch {
            collapsed: Some(true),
            ..Default::default()
        };
        b.patch_group(cx, &g, patch);
        b.tab(cx, "w-list");
        g
    });
    let from = b.row(cx, &d).center();
    b.drag_and_drop_in_work(cx, from, &work, |b, cx| {
        b.drawn(cx, "group-header").center()
    });
    let s = b.state();
    assert_eq!(s.tab(d.as_str()).map(|t| t.profile_id.clone()), Some(work));
    assert_eq!(s.group_of(d.as_str()).map(|g| g.id.clone()), Some(g));
}

#[gpui::test]
fn a_cancelled_drag_over_the_bookmarks_bar_leaves_no_spot_for_the_next_page_drop(
    cx: &mut TestAppContext,
) {
    let b = Side::open(cx);
    b.set(
        cx,
        SettingsPatch::new()
            .set("addressBar", "toolbar")
            .set("bookmarksBar", "always"),
    );
    let [t1, t2, _] = b.tabs(cx, ["a", "b", "shown"]);
    let profile = b.profile();
    let bar_urls = || -> Vec<String> {
        let s = b.state();
        s.bookmarks_of(&profile).map_or_else(Vec::new, |tree| {
            tree.children(tree.bar().as_str())
                .iter()
                .filter_map(|id| match tree.get(id.as_str()) {
                    Some(ardia_state::bookmarks::BookmarkNode::Url { url, .. }) => {
                        Some(url.clone())
                    }
                    _ => None,
                })
                .collect()
        })
    };
    crate::pages::bookmarks::edits::add_url_to_bar(
        b.host.store(),
        &profile,
        "Alpha",
        "https://alpha.example/",
    )
    .expect("bar bookmark");
    b.settle(cx);

    let r1 = b.row(cx, &t1).center();
    let mut v = b.start_drag(cx, r1, point(px(12.), px(0.)));
    let bar = v.debug_bounds("bookmarks-bar").expect("bar");
    let over_bar = point(bar.right() - px(30.), bar.center().y);
    drag_over(&mut v, over_bar, 3);
    b.keys(cx, "escape");
    release(&mut b.visual(cx), over_bar);
    assert_eq!(bar_urls(), ["https://alpha.example/"]);

    b.set(cx, SettingsPatch::new().set("bookmarksBar", "never"));
    b.settle(cx);
    assert!(b.bounds(cx, "bookmarks-bar").is_none());
    let r2 = b.row(cx, &t2).center();
    let page = b.drawn(cx, "content-card");
    let on_page = point(page.center().x, page.bottom() - px(80.));
    let mut v = b.start_drag(cx, r2, point(px(12.), px(0.)));
    drag_over(&mut v, on_page, 3);
    release(&mut v, on_page);
    assert_eq!(bar_urls(), ["https://alpha.example/"]);
}

#[gpui::test]
fn the_outgoing_page_of_a_swipe_keeps_its_own_live_folders(cx: &mut TestAppContext) {
    use crate::sidebar::live_folders::rows;
    let _clock = SteppedClock::start();
    let b = Side::open(cx);
    b.set(cx, SettingsPatch::new().set("showClearButton", false));
    b.tab(cx, "home");
    let (home, work) = (b.profile(), b.work_profile(cx));
    b.switch_to(cx, &work);
    b.tab(cx, "work");
    let mut live = rows::fixtures::folder(rows::FolderKind::PullRequests);
    live.after = Some(None);
    live.profile_id = work;
    let status = Some(rows::Status {
        state: rows::FetchState::Idle,
        last_fetch: Some(0),
        error: None,
    });
    let items = vec![rows::fixtures::pr("1", rows::Section::Authored, None)];
    let data = rows::FolderData {
        items,
        status,
        ..Default::default()
    };
    b.host.set_live_folder(live, data);
    b.redraw(cx);
    b.wait_paging(cx);
    let has = |cx: &mut TestAppContext| {
        (
            b.bounds(cx, "live-folder-header").is_some(),
            b.bounds(cx, "clear-divider").is_some(),
        )
    };
    let before = has(cx);
    b.page_to(&home);
    b.redraw(cx);
    let paging = pager::paging(b.window.as_str());
    let during = has(cx);
    assert_eq!((before, paging, during), ((true, true), true, (true, true)));
}
