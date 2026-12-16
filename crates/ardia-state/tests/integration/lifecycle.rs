use crate::common;
use crate::common::{World, check_invariants, reloaded};
use ardia_state::actions::{Action, ActionError, GroupPatch, NewTab, Outcome, PageUpdate, Topics};
use ardia_state::ids::{EntryId, ProfileId, SplitId};
use ardia_state::model::{LiveItem, Orientation, PageKind, SidebarSide, TabLayout, TabPin};
use ardia_state::persistence::session::{LoadOptions, session_from_doc};
use ardia_state::settings::{AfterClosingTab, NewTabPosition, SettingsPatch};
use ardia_state::splits::SplitSide;
use ardia_state::state::BrowserState;
use ardia_state::tabs::Tab;
use ardia_state::windows::{BrowserWindow, WindowKind};
use ardia_state::{GroupId, TabId, WindowId};
use serde_json::{Value, json};
use std::sync::Arc;

fn ids(tabs: &[&TabId]) -> Vec<TabId> {
    tabs.iter().map(|t| (*t).clone()).collect()
}

fn counted(out: &Outcome, field: &str) -> u64 {
    let f = |(n, c): &(&'static str, u64)| (*n == field).then_some(*c);
    out.counts.iter().filter_map(f).sum()
}

struct Env {
    w: World,
    win: WindowId,
}

impl Env {
    fn new() -> Self {
        let mut w = World::new();
        let win = w.open();
        Self { w, win }
    }

    fn with_top_app() -> (Self, TabId) {
        let mut e = Self::new();
        let app = e.tab("app.com");
        e.pin(&app, TabPin::TILE);
        e.set_url(&app, "https://app.com/inbox");
        (e, app)
    }

    fn s(&self) -> &BrowserState {
        &self.w.state
    }

    fn win(&self) -> &BrowserWindow {
        &self.s().windows[&self.win]
    }

    fn tab_of(&self, tab: &TabId) -> &Tab {
        &self.s().tabs[tab]
    }

    fn act(&mut self, action: Action) -> Outcome {
        self.w.act(action)
    }

    fn open_win(&mut self, kind: WindowKind, profile: Option<ProfileId>, url: &str) -> WindowId {
        let a = Action::OpenWindow {
            kind,
            profile,
            url: Some(url.into()),
            frame: None,
        };
        self.act(a).window.unwrap()
    }

    fn tab(&mut self, url: &str) -> TabId {
        let win = self.win.clone();
        self.w.open_tab(&win, url)
    }

    fn tabs<const N: usize>(&mut self, urls: [&str; N]) -> [TabId; N] {
        urls.map(|u| self.tab(u))
    }

    fn active(&self) -> TabId {
        self.w.active(&self.win)
    }

    fn order(&self) -> Vec<TabId> {
        self.w.order(&self.win)
    }

    fn assert_urls(&self, expected: &[&str]) {
        self.assert_win_urls(&self.win, expected);
    }

    fn assert_win_urls(&self, win: &WindowId, expected: &[&str]) {
        let fmt = |s: &&str| {
            if s.is_empty() {
                String::new()
            } else {
                format!("https://{s}")
            }
        };
        assert_eq!(
            self.w.urls(win),
            expected.iter().map(fmt).collect::<Vec<_>>()
        );
    }

    fn index_of(&self, tab: &TabId) -> usize {
        self.order().iter().position(|t| t == tab).unwrap()
    }

    fn blank(&self) -> TabId {
        self.order()
            .into_iter()
            .find(|t| self.tab_of(t).url.is_empty())
            .unwrap()
    }

    fn activate(&mut self, tab: &TabId) {
        self.act(Action::ActivateTab { tab: tab.clone() });
    }

    fn navigate(&mut self, tab: &TabId, input: &str) {
        let (tab, input) = (tab.clone(), input.into());
        self.act(Action::Navigate { tab, input });
    }

    fn set_page(&mut self, tab: &TabId, f: impl FnOnce(&mut PageUpdate)) -> Outcome {
        let mut update = PageUpdate::default();
        f(&mut update);
        self.act(Action::UpdatePage {
            tab: tab.clone(),
            update,
        })
    }

    fn set_url(&mut self, tab: &TabId, url: &str) -> Outcome {
        self.set_page(tab, |u| u.url = Some(url.into()))
    }

    fn pin(&mut self, tab: &TabId, pin: TabPin) {
        self.act(Action::SetPin {
            tab: tab.clone(),
            pin: Some(pin),
        });
    }

    fn set<V: serde::Serialize>(&mut self, key: &str, value: V) -> Outcome {
        self.patch(SettingsPatch::new().set(key, value))
    }

    fn patch(&mut self, patch: SettingsPatch) -> Outcome {
        let a = Action::UpdateSettings {
            patch,
            from_sync: false,
        };
        self.act(a)
    }

    fn toggle_sidebar(&mut self, win: &WindowId) {
        let window = win.clone();
        self.act(Action::ToggleSidebar { window });
    }

    fn set_layout(&mut self, win: Option<&WindowId>, layout: TabLayout) {
        let window = win.cloned();
        self.act(Action::SetTabLayout { window, layout });
    }

    fn group(&mut self, tabs: &[&TabId], name: &str) -> GroupId {
        let (tabs, name) = (ids(tabs), name.into());
        self.act(Action::CreateGroup { tabs, name }).group.unwrap()
    }

    fn collapse(&mut self, group: &GroupId) {
        let patch = GroupPatch {
            collapsed: Some(true),
            ..Default::default()
        };
        let group = group.clone();
        self.act(Action::UpdateGroup { group, patch });
    }

    fn split(&mut self, tabs: &[&TabId], orientation: Orientation) -> SplitId {
        let a = Action::SplitTabs {
            tabs: ids(tabs),
            orientation,
        };
        self.act(a).split.unwrap()
    }

    fn profile(&mut self, name: &str) -> ProfileId {
        let (name, color, icon) = (name.into(), None, None);
        let a = Action::CreateProfile { name, color, icon };
        self.act(a).profile.unwrap()
    }

    fn switch(&mut self, win: &WindowId, profile: &ProfileId) {
        let (window, profile) = (win.clone(), profile.clone());
        self.act(Action::SwitchProfile { window, profile });
    }

    fn sleep(&mut self, tabs: &[&TabId]) {
        self.act(Action::SleepTabs { tabs: ids(tabs) });
    }

    fn cycle(&mut self, delta: i32) -> Outcome {
        let window = self.win.clone();
        self.act(Action::CycleTab { window, delta })
    }

    fn step(&mut self, delta: i32) -> TabId {
        self.cycle(delta);
        self.active()
    }

    fn select(&mut self, index: usize) -> TabId {
        let (window, index) = (self.win.clone(), Some(index));
        self.act(Action::SelectTabAt { window, index });
        self.active()
    }

    fn peek(&mut self, url: &str, source: Option<&TabId>) -> TabId {
        let (window, url, source) = (self.win.clone(), url.into(), source.cloned());
        let a = Action::OpenPeek {
            window,
            url,
            source,
        };
        self.act(a).tab.unwrap()
    }

    fn promote_little(&mut self, win: &WindowId) {
        let window = win.clone();
        self.act(Action::PromoteLittleArdia { window });
    }

    fn reopen(&mut self, win: Option<&WindowId>) {
        let window = win.cloned();
        self.act(Action::ReopenClosed { window });
    }

    fn close_win(&mut self, win: &WindowId) {
        let window = win.clone();
        self.act(Action::CloseWindow { window });
    }

    fn close(&mut self, tabs: &[&TabId], last_closes_window: bool) -> Outcome {
        let tabs = ids(tabs);
        let a = Action::CloseTabs {
            tabs,
            last_closes_window,
        };
        self.act(a)
    }

    fn visit(&mut self, profile: &ProfileId, url: &str, title: &str) {
        let (profile, url, title, favicon) = (profile.clone(), url.into(), title.into(), None);
        let a = Action::RecordVisit {
            profile,
            url,
            title,
            favicon,
        };
        self.act(a);
    }

    fn invalid(&mut self, action: Action) {
        assert!(matches!(
            self.w.try_act(action),
            Err(ActionError::Invalid(_))
        ));
    }

    fn reload_with(&self, mutate: impl FnOnce(&mut Value)) -> Env {
        let mut doc = self.s().to_session_value();
        mutate(&mut doc);
        let obj = doc.as_object().unwrap().clone();
        let (data, _) = session_from_doc(obj, LoadOptions::default());
        let w = World::from_state(BrowserState::from_session(data, self.w.now));
        Env {
            w,
            win: self.win.clone(),
        }
    }

    fn check(&self) {
        check_invariants(self.s());
    }
}

#[test]
fn new_window_and_last_tab_closing_lifecycle() {
    let mut e = Env::new();
    assert_eq!(e.win().kind, WindowKind::Main);
    assert_eq!(e.win().tab_ids.len(), 1);
    assert_eq!(e.w.active_url(&e.win), "");
    assert_eq!(e.s().focus_order[0], e.win);
    assert_eq!(e.s().last_profile_id.as_ref(), Some(&e.w.default_profile()));
    e.check();

    let only = e.active();
    e.navigate(&only, "example.com");
    e.close(&[&only], false);
    assert!(e.s().windows.contains_key(&e.win));
    e.assert_urls(&[""]);
    assert_eq!(e.s().closed.tabs.len(), 1);
    let blank = e.active();
    e.navigate(&blank, "example.org");
    assert_eq!(e.close(&[&blank], true).closed_windows, vec![e.win.clone()]);
    assert!(e.s().windows.is_empty() && e.s().closed.windows.len() == 1);
    e.reopen(None);
    let back = e.s().window_order[0].clone();
    e.assert_win_urls(&back, &["example.org"]);
    e.check();

    let mut e = Env::new();
    let two = e.w.open();
    let moving = e.w.active(&two);
    e.navigate(&moving, "moving.com");
    assert_eq!(e.tab_of(&moving).url, "https://moving.com");
    let (tab, window) = (moving.clone(), e.win.clone());
    let a = Action::MoveTab {
        tab,
        window,
        index: 0,
    };
    e.act(a);
    assert!(!e.s().windows.contains_key(&two));
    assert_eq!(e.tab_of(&moving).window_id, e.win);
    assert_eq!(e.active(), moving);
    e.check();
}

#[test]
fn new_tabs_follow_the_position_setting_and_their_opener() {
    let mut e = Env::new();
    let [a, b] = e.tabs(["a.com", "b.com"]);
    e.assert_urls(&["", "a.com", "b.com"]);
    assert_eq!(e.active(), b);
    let win = e.win.clone();
    let c1 = e.w.open_child(&win, &a, "c1.com", true);
    let c2 = e.w.open_child(&win, &a, "c2.com", true);
    assert_eq!(e.order()[1..4], [a.clone(), c1.clone(), c2]);
    assert_eq!(e.active(), b);
    let front = e.w.open_child(&win, &a, "front.com", false);
    assert_eq!(e.order()[2], front);
    assert_eq!(e.active(), front);
    e.set("newTabPosition", NewTabPosition::Top);
    let top = e.tab("top.com");
    assert_eq!(e.order()[0], top);
    e.set("newTabPosition", NewTabPosition::NextToCurrent);
    e.activate(&c1);
    let next = e.tab("next.com");
    assert_eq!(e.order()[e.index_of(&c1) + 1], next);
    e.check();
}

#[test]
fn typed_text_becomes_a_search_or_an_address() {
    let mut e = Env::new();
    let t = e.tab("rust borrow checker");
    let searched = e.tab_of(&t).url.clone();
    assert!(searched.starts_with("https://www.google.com/search?q=rust"));
    e.navigate(&t, "example.com/path");
    let tab = e.tab_of(&t);
    assert_eq!(tab.url, searched);
    assert_eq!(
        tab.live.navigation.as_deref(),
        Some("https://example.com/path")
    );
    assert_eq!(tab.page.kind, PageKind::Loaded);
    e.set_url(&t, "https://example.com/path");
    assert_eq!(e.tab_of(&t).url, "https://example.com/path");
    assert_eq!(e.tab_of(&t).live.navigation, None);
    e.invalid(Action::Navigate {
        tab: t,
        input: "   ".into(),
    });
}

#[test]
fn closing_the_active_tab_follows_after_closing_tab_and_counts_wakes() {
    let mut e = Env::new();
    let first = e.active();
    let [a, b, c] = e.tabs(["a.com", "b.com", "c.com"]);
    e.activate(&a);
    e.activate(&c);
    e.close(&[&c], false);
    assert_eq!(e.active(), a);
    e.set("afterClosingTab", AfterClosingTab::TabAbove);
    e.activate(&b);
    e.close(&[&b], false);
    assert_eq!(e.active(), a);
    e.set("afterClosingTab", AfterClosingTab::TabBelow);
    e.close(&[&a], false);
    assert_eq!(e.active(), first);

    let [d, f] = e.tabs(["d.com", "f.com"]);
    e.activate(&f);
    e.activate(&d);
    e.sleep(&[&f]);
    assert!(e.tab_of(&f).page.is_asleep());
    assert_eq!(
        counted(&e.close(&[&d], false), "closes_woke_sleeping_tab"),
        1
    );
    assert_eq!(e.active(), f);
    let g = e.tab("g.com");
    e.activate(&g);
    e.activate(&f);
    assert_eq!(
        counted(&e.close(&[&f], false), "closes_woke_sleeping_tab"),
        0
    );
    assert_eq!(e.active(), g);
    e.check();
}

#[test]
fn closing_a_pinned_tab_unloads_it_and_returns_home() {
    let mut e = Env::new();
    let mail = e.tab("mail.com");
    e.pin(&mail, TabPin::TILE);
    assert_eq!(e.order()[0], mail);
    assert_eq!(
        e.tab_of(&mail).pinned_url.as_deref(),
        Some("https://mail.com")
    );
    e.set_url(&mail, "https://mail.com/inbox/42");
    e.close(&[&mail], false);
    let tab = e.tab_of(&mail);
    assert!(tab.page.is_asleep() && tab.url == "https://mail.com" && e.active() != mail);
    let ct = &e.s().closed.tabs[0];
    assert!(ct.pinned_tile && ct.tab.url == "https://mail.com/inbox/42");
    e.act(Action::ReturnToPinnedUrl { tab: mail.clone() });
    assert_eq!(e.tab_of(&mail).page.kind, PageKind::Loaded);
    e.check();
}

#[test]
fn reopening_closed_tabs_restores_position_mute_and_group_slot() {
    let mut e = Env::new();
    let win = e.win.clone();
    let [_a, b, _c] = e.tabs(["a.com", "b.com", "c.com"]);
    e.act(Action::SetMuted {
        tab: b.clone(),
        muted: true,
    });
    e.close(&[&b], false);
    e.assert_urls(&["", "a.com", "c.com"]);
    e.reopen(Some(&win));
    e.assert_urls(&["", "a.com", "b.com", "c.com"]);
    let back = e.active();
    let wake = format!("restore:{b}");
    assert!(e.tab_of(&back).muted);
    assert_eq!(e.tab_of(&back).page.wake.as_deref(), Some(wake.as_str()));
    assert!(e.s().closed.tabs.is_empty());
    e.invalid(Action::ReopenClosed { window: None });
    e.check();

    for closed in 0..3 {
        let mut e = Env::new();
        let win = e.win.clone();
        e.tab("x.com");
        let m = e.tabs(["a.com", "b.com", "c.com"]);
        e.tab("y.com");
        let group = e.group(&[&m[0], &m[1], &m[2]], "G");
        let before = e.order();
        e.close(&[&m[closed]], false);
        assert_eq!(e.s().groups[&group].tab_ids.len(), 2);
        e.reopen(Some(&win));
        let back = e.active();
        let rep = |id: &TabId| {
            if *id == m[closed] {
                back.clone()
            } else {
                id.clone()
            }
        };
        let swap = |xs: &[TabId]| xs.iter().map(rep).collect::<Vec<_>>();
        assert_eq!(e.s().groups[&group].tab_ids, swap(&m), "{closed}");
        assert_eq!(e.order(), swap(&before), "{closed}");
        e.check();
    }
}

#[test]
fn closing_a_window_saves_it_and_parks_its_pins_for_the_next_one() {
    let mut e = Env::new();
    let [pin, a, b] = e.tabs(["pinned.com", "a.com", "b.com"]);
    e.pin(&pin, TabPin::TILE);
    e.group(&[&a, &b], "Work");
    let win = e.win.clone();
    e.close_win(&win);
    let closed = &e.s().closed.windows[0];
    let urls: Vec<&str> = closed
        .tabs
        .iter()
        .map(|t| t.snapshot.url.as_str())
        .collect();
    assert_eq!(urls, ["", "https://a.com", "https://b.com"]);
    assert_eq!(closed.groups.len(), 1);
    assert_eq!(closed.groups[0].tab_indexes, [1, 2]);
    let profile = e.w.default_profile();
    assert_eq!(e.s().persisted.parked_pins[&profile].tabs.len(), 1);
    let next = e.w.open();
    assert!(e.s().persisted.parked_pins.is_empty());
    e.assert_win_urls(&next, &["pinned.com", ""]);
    let adopted = e.tab_of(&e.w.order(&next)[0]);
    assert!(adopted.page.is_asleep() && adopted.is_pinned());
    e.reopen(Some(&next));
    let restored = e.s().window_order.last().unwrap().clone();
    e.assert_win_urls(&restored, &["pinned.com", "", "a.com", "b.com"]);
    let groups = &e.s().groups;
    let g = groups.values().find(|g| g.window_id == restored).unwrap();
    assert_eq!(g.name, "Work");
    assert_eq!(g.tab_ids.len(), 2);
    e.check();
}

#[test]
fn splits_hold_two_to_three_panes_and_dissolve_below_two() {
    let mut e = Env::new();
    let [a, _x, b] = e.tabs(["a.com", "x.com", "b.com"]);
    let split = e.split(&[&a, &b], Orientation::Horizontal);
    assert_eq!(e.order()[e.index_of(&a) + 1], b);
    let open_pane = |e: &mut Env, url: Option<&str>| {
        let (window, side, url) = (e.win.clone(), SplitSide::Right, url.map(Into::into));
        Action::OpenSplitPane { window, side, url }
    };
    let a1 = open_pane(&mut e, Some("c.com"));
    e.act(a1);
    assert_eq!(e.s().splits[&split].pane_count(), 3);
    let a2 = open_pane(&mut e, None);
    e.invalid(a2);
    let (active, window) = (e.active(), e.win.clone());
    e.act(Action::FocusPane { window, delta: 1 });
    assert_ne!(e.active(), active);
    e.close(&[&a], false);
    assert_eq!(e.s().splits[&split].pane_count(), 2);
    e.check();
    let tab = e.s().splits[&split].tab_ids()[0].clone();
    e.act(Action::RemoveFromSplit { tab });
    assert!(e.s().splits.is_empty());
    let (tabs, orientation) = (vec![b], Orientation::Vertical);
    e.invalid(Action::SplitTabs { tabs, orientation });
    e.check();
}

#[test]
fn groups_gather_tabs_and_reopen_flat_or_nested_trees() {
    let mut e = Env::new();
    let win = e.win.clone();
    let [a, b, c] = e.tabs(["a.com", "b.com", "c.com"]);
    let group = e.group(&[&a, &c], " Reading ");
    assert_eq!(e.s().groups[&group].name, "Reading");
    assert_eq!(e.order()[e.index_of(&a) + 1], c);
    let (g_id, tabs) = (group.clone(), vec![b.clone()]);
    e.act(Action::AddToGroup { group: g_id, tabs });
    assert_eq!(e.s().groups[&group].tab_ids.len(), 3);
    e.act(Action::RemoveFromGroups { tabs: vec![b] });
    assert_eq!(e.s().groups[&group].tab_ids, [a.clone(), c]);
    e.act(Action::CloseGroup { group });
    assert!(e.s().groups.is_empty() && !e.s().tabs.contains_key(&a));
    assert_eq!(e.s().closed.groups.len(), 1);
    e.reopen(Some(&win));
    let back = e.s().groups.values().next().unwrap();
    assert_eq!(back.name, "Reading");
    assert_eq!(back.tab_ids.len(), 2);
    let group = back.id.clone();
    e.act(Action::Ungroup { group });
    assert!(e.s().groups.is_empty());
    e.check();

    for close_outer in [true, false] {
        let mut e = Env::new();
        let win = e.win.clone();
        let [a, b, c, d] = e.tabs(["a.com", "b.com", "c.com", "d.com"]);
        let all = [&a, &b, &c, &d];
        let outer = e.group(if close_outer { &all } else { &all[1..3] }, "Outer");
        let inner = e.group(&[&b, &c], "Inner");
        assert_eq!(e.s().groups[&inner].parent_id.as_ref(), Some(&outer));
        if close_outer {
            e.collapse(&inner);
        }
        let group = if close_outer { outer } else { inner };
        e.act(Action::CloseGroup { group });
        assert!(e.s().groups.is_empty());
        let entry = e.s().closed.groups.last().unwrap();
        assert_eq!(entry.group.name, "Outer");
        if close_outer {
            assert_eq!(entry.nested.len(), 1);
        }
        e.reopen(Some(&win));
        let groups = &e.s().groups;
        let root = groups.values().find(|g| g.parent_id.is_none()).unwrap();
        let child = groups.values().find(|g| g.parent_id.is_some()).unwrap();
        assert_eq!(child.parent_id.as_ref(), Some(&root.id));
        assert!(root.name == "Outer" && child.name == "Inner");
        assert!(child.collapsed == close_outer && child.tab_ids.len() == 2);
        assert_eq!(root.tab_ids.len(), if close_outer { 4 } else { 2 });
        e.check();
    }
}

#[test]
fn profiles_switch_per_window_and_deleting_one_moves_windows_away() {
    let mut e = Env::new();
    let win = e.win.clone();
    let home = e.active();
    let work = e.profile("Work");
    let (name, color, icon) = ("  ".into(), None, None);
    e.invalid(Action::CreateProfile { name, color, icon });
    e.switch(&win, &work);
    let work_tab = e.active();
    assert_eq!(e.win().profile_id, work);
    assert_eq!(e.tab_of(&work_tab).profile_id, work);
    assert_ne!(work_tab, home);
    assert_eq!(e.s().last_active_profile(), work);
    let default = e.w.default_profile();
    e.switch(&win, &default);
    assert_eq!(e.active(), home);
    e.switch(&win, &work);
    e.act(Action::DeleteProfile { profile: work });
    assert_eq!(e.win().profile_id, default);
    assert!(!e.s().tabs.contains_key(&work_tab));
    e.invalid(Action::DeleteProfile { profile: default });
    e.check();
}

#[test]
fn auto_hide_and_tab_layout_settings_manage_window_overrides() {
    let mut e = Env::new();
    let win = e.win.clone();
    assert!(!e.s().settings.auto_hide_tabs);
    e.toggle_sidebar(&win);
    assert_eq!(e.win().auto_hide_tabs, Some(true));
    assert!(!e.s().sidebar_shown(win.as_str()));
    let patch = SettingsPatch::new()
        .set("tabLayout", TabLayout::Sidebar)
        .set("autoHideTabs", false)
        .set("appearance", "dark");
    e.patch(patch);
    assert_eq!(e.win().auto_hide_tabs, Some(true));
    assert!(!e.s().sidebar_shown(win.as_str()));
    e.set("autoHideTabs", true);
    assert_eq!(e.win().auto_hide_tabs, None);
    assert!(e.s().auto_hides_tabs(win.as_str()));
    assert!(e.set("autoHideTabs", true).changes.is_empty());
    assert!(e.set("sidebarWidth", "wide").changes.is_empty());

    let check_layout = |e: &Env, ov: Option<TabLayout>, eff: TabLayout| {
        assert_eq!(e.win().tab_layout, ov);
        assert_eq!(e.s().tab_layout(e.win.as_str()), eff);
    };
    assert_eq!(e.s().settings.tab_layout, TabLayout::Sidebar);
    e.set_layout(Some(&win), TabLayout::Top);
    check_layout(&e, Some(TabLayout::Top), TabLayout::Top);
    e.set_layout(None, TabLayout::Sidebar);
    check_layout(&e, None, TabLayout::Sidebar);
    e.set_layout(Some(&win), TabLayout::Top);
    assert!(e.set("tabLayout", "diagonal").changes.is_empty());
    check_layout(&e, Some(TabLayout::Top), TabLayout::Top);
    let patch = SettingsPatch::new()
        .set("tabLayout", TabLayout::Sidebar)
        .set("sidebarSide", SidebarSide::Right);
    e.patch(patch);
    check_layout(&e, None, TabLayout::Sidebar);
    assert_eq!(e.s().sidebar_side(win.as_str()), SidebarSide::Right);
}

#[test]
fn global_setting_writes_clear_overrides_of_closed_windows() {
    let reopen_after = |ov: fn(&mut Env, &WindowId), global: fn(&mut Env)| {
        let mut e = Env::new();
        let gone = e.w.open();
        e.w.open_tab(&gone, "a.com");
        ov(&mut e, &gone);
        e.close_win(&gone);
        let id = e.s().closed.windows.last().unwrap().id.clone();
        global(&mut e);
        let a = Action::RestoreClosed { id, window: None };
        let back = e.act(a).window.unwrap();
        (e, back)
    };
    let (e, back) = reopen_after(
        |e, g| e.set_layout(Some(g), TabLayout::Top),
        |e| e.set_layout(None, TabLayout::Sidebar),
    );
    assert_eq!(e.s().windows[&back].tab_layout, None);
    assert_eq!(e.s().tab_layout(back.as_str()), TabLayout::Sidebar);

    let (e, back) = reopen_after(
        |e, g| {
            e.toggle_sidebar(g);
            assert_eq!(e.s().windows[g].auto_hide_tabs, Some(true));
        },
        |e| {
            e.set("autoHideTabs", true);
            e.set("autoHideTabs", false);
        },
    );
    assert_eq!(e.s().windows[&back].auto_hide_tabs, None);
    assert!(e.s().sidebar_shown(back.as_str()));
}

#[test]
fn clearing_unpinned_tabs_and_undo_invalidation() {
    let mut e = Env::new();
    let [pin, music, _a, current] = e.tabs(["pinned.com", "music.com", "a.com", "current.com"]);
    e.pin(&pin, TabPin::Row);
    e.set_page(&music, |u| u.audible = Some(true));
    let window = e.win.clone();
    e.act(Action::ClearUnpinned {
        window: window.clone(),
    });
    e.assert_urls(&["pinned.com", "music.com", "current.com"]);
    assert_eq!(e.active(), current);
    e.act(Action::UndoClear {
        window: window.clone(),
    });
    e.assert_urls(&["pinned.com", "music.com", "a.com", "current.com"]);
    assert!(e.s().closed.tabs.is_empty());
    e.invalid(Action::UndoClear { window });
    e.check();

    for by_pin in [true, false] {
        let mut e = Env::new();
        let [_a, _b, current] = e.tabs(["a.com", "b.com", "current.com"]);
        let window = e.win.clone();
        e.act(Action::ClearUnpinned {
            window: window.clone(),
        });
        assert!(ardia_state::closed::can_undo_clear(e.s(), &window));
        if by_pin {
            e.pin(&current, TabPin::Row);
        } else {
            e.act(Action::ClearRecentlyClosed { window: None });
        }
        assert!(!ardia_state::closed::can_undo_clear(e.s(), &window));
        let before = e.order();
        e.invalid(Action::UndoClear { window });
        assert_eq!(e.order(), before);
    }
}

#[test]
fn peeks_float_over_the_page_until_promoted_or_source_changes() {
    let mut e = Env::new();
    let source = e.tab("source.com");
    let peek = e.peek("peek.com", Some(&source));
    assert!(e.tab_of(&peek).live.peek && !e.order().contains(&peek));
    assert!(!e.s().session_json().contains("peek.com"));
    e.check();
    let window = e.win.clone();
    e.act(Action::PromotePeek {
        window: window.clone(),
    });
    assert_eq!(e.order()[e.index_of(&source) + 1], peek);
    assert_eq!(e.active(), peek);
    assert!(e.win().chrome.peek.is_none());
    e.peek("again.com", None);
    e.act(Action::ClosePeek {
        window: window.clone(),
    });
    assert!(e.s().tabs.values().all(|t| !t.live.peek));

    let [a, b] = e.tabs(["a.com", "b.com"]);
    e.activate(&a);
    let peek = e.peek("peek.com", None);
    assert!(e.s().shown_peek(e.win.as_str()).is_some());
    e.activate(&b);
    assert!(e.s().shown_peek(e.win.as_str()).is_none());
    e.set_url(&a, "https://a.com#section");
    assert!(e.s().tabs.contains_key(&peek));
    e.set_url(&peek, "https://peek.com/next");
    assert!(e.s().tabs.contains_key(&peek));
    e.set_url(&a, "https://a.com/elsewhere");
    assert!(!e.s().tabs.contains_key(&peek));
    e.activate(&a);
    let again = e.peek("peek.com", None);
    e.close(&[&a], false);
    assert!(!e.s().tabs.contains_key(&again) && e.win().chrome.peek.is_none());
    let (url, source) = ("x.com".into(), Some(TabId::new("tab-elsewhere")));
    e.invalid(Action::OpenPeek {
        window,
        url,
        source,
    });
    e.check();
}

#[test]
fn little_ardia_promotes_and_reopens_its_pages() {
    let mut e = Env::new();
    let little = e.open_win(WindowKind::LittleArdia, None, "link.com");
    assert!(!e.s().session_json().contains("link.com"));
    let page = e.w.active(&little);
    e.promote_little(&little);
    assert!(!e.s().windows.contains_key(&little));
    assert_eq!(e.tab_of(&page).window_id, e.win);
    assert_eq!(e.active(), page);
    assert_eq!(e.s().focus_order[0], e.win);

    let little2 = e.open_win(WindowKind::LittleArdia, None, "first.com");
    let shown = e.w.open_tab(&little2, "shown.com");
    assert!(e.w.active(&little2) == shown && e.w.order(&little2)[0] != shown);
    e.promote_little(&little2);
    assert_eq!(e.tab_of(&shown).window_id, e.win);
    assert_eq!(e.active(), shown);

    let little3 = e.open_win(WindowKind::LittleArdia, None, "reopen.com");
    let page = e.w.active(&little3);
    e.close(&[&page], false);
    assert!(!e.s().windows.contains_key(&little3));
    e.reopen(None);
    let wins = &e.s().windows;
    let back = wins
        .values()
        .find(|w| w.kind == WindowKind::LittleArdia)
        .unwrap();
    assert_eq!(e.tab_of(&back.tab_ids[0]).url, "https://reopen.com");
    e.check();
}

#[test]
fn little_ardia_profile_switching_promotes_and_preserves_page() {
    for with_hidden in [false, true] {
        let mut e = Env::new();
        let work = e.profile("Work");
        let prof = (!with_hidden).then(|| e.w.default_profile());
        let little = e.open_win(WindowKind::LittleArdia, prof, "link.com");
        let mut hidden_url = None;
        if with_hidden {
            let active = e.w.active(&little);
            e.set_page(&active, |u| {
                u.url = Some("data:text/html,<h1>hi there</h1>".into());
                u.title = Some("hi there".into());
                u.favicon = Some(Some("https://link.com/favicon.ico".into()));
            });
            let (url, background) = (Some("hidden.com".into()), true);
            let tab = NewTab {
                url,
                background,
                ..Default::default()
            };
            let window = little.clone();
            let hidden = e.act(Action::NewTab { window, tab }).tab.unwrap();
            hidden_url = Some(e.tab_of(&hidden).url.clone());
        }
        let before = e.tab_of(&e.w.active(&little)).clone();
        let closed_before = e.s().closed.tabs.len();
        e.switch(&little, &work);
        let page = e.tab_of(&e.w.active(&little)).clone();
        assert_eq!(e.s().windows[&little].tab_ids, vec![page.id.clone()]);
        assert!(page.profile_id == work && page.url == before.url);
        assert!(page.title == before.title && page.favicon == before.favicon);
        let slice = &e.s().closed.tabs[closed_before..];
        let rec: Vec<&str> = slice.iter().map(|c| c.tab.url.as_str()).collect();
        assert_eq!(rec, hidden_url.as_deref().into_iter().collect::<Vec<_>>());
        if !with_hidden {
            e.promote_little(&little);
            assert!(!e.s().windows.contains_key(&little));
            assert_eq!(e.tab_of(&page.id).window_id, e.win);
            assert_eq!(e.win().profile_id, work);
            assert_eq!(e.active(), page.id);
            assert_eq!(e.s().focus_order[0], e.win);
        }
        e.check();
    }
}

#[test]
fn incognito_windows_stay_private() {
    let mut e = Env::new();
    let private = e.open_win(WindowKind::Incognito, None, "secret.com");
    let profile = e.s().windows[&private].profile_id.clone();
    assert!(profile.is_incognito() && profile.incognito_original() == e.w.default_profile());
    let tab = e.w.active(&private);
    let (pin, window) = (Some(TabPin::TILE), e.win.clone());
    e.invalid(Action::SetPin {
        tab: tab.clone(),
        pin,
    });
    e.invalid(Action::MoveTab {
        tab: tab.clone(),
        window,
        index: 0,
    });
    e.visit(&profile, "https://secret.com", "Secret");
    assert!(e.s().history.is_empty());
    e.close(&[&tab], false);
    assert!(!e.s().session_json().contains("secret.com"));
    assert_eq!(e.s().last_profile_id.as_ref(), Some(&e.w.default_profile()));
    e.check();
}

#[test]
fn page_updates_fullscreen_and_forgetting_pages() {
    let mut e = Env::new();
    let t = e.tab("a.com");
    let title = e.set_page(&t, |u| u.title = Some("A".into()));
    assert!(title.changes.persists_session() && title.changes.cosmetic_only);
    let progress = e.set_page(&t, |u| {
        u.progress = Some(0.5);
        u.loading = Some(true);
    });
    assert!(!progress.changes.persists_session() && progress.changes.topics.contains(Topics::LIVE));
    assert_eq!(progress.changes.tabs, std::slice::from_ref(&t));
    assert!(!e.set_url(&t, "https://b.com").changes.cosmetic_only);
    let find = Default::default();
    assert!(
        !e.act(Action::SetFind { tab: t, find })
            .changes
            .persists_session()
    );

    let video = e.tab("video.com");
    let fs = |e: &Env| e.s().fullscreen_tab(e.win.as_str()).map(|t| t.id.clone());
    assert_eq!(fs(&e), None);
    e.set_page(&video, |u| u.fullscreen = Some(true));
    assert_eq!(fs(&e), Some(video.clone()));
    let [loaded, asleep, shown] = e.tabs(["loaded.com", "asleep.com", "shown.com"]);
    assert_eq!(e.active(), shown);
    assert_eq!(fs(&e), None);
    e.set_page(&video, |u| u.fullscreen = Some(false));
    assert!(!e.tab_of(&video).live.fullscreen);

    e.sleep(&[&asleep]);
    assert_eq!(e.tab_of(&loaded).page.kind, PageKind::Loaded);
    e.act(Action::ForgetPages {
        tabs: ids(&[&loaded, &asleep]),
    });
    assert_eq!(e.tab_of(&loaded).page.kind, PageKind::Idle);
    assert_eq!(e.tab_of(&asleep).page.kind, PageKind::Asleep);
    assert_eq!(e.active(), shown);
    e.check();
}

#[test]
fn failed_actions_leave_the_state_untouched() {
    use Action::*;
    let mut e = Env::new();
    let before = e.s().session_json();
    let g = TabId::new("tab-ghost");
    let gw = WindowId::new("w-ghost");
    let a = e.active();
    let w = e.win.clone();
    let mut reject = |action: Action| {
        let shown = format!("{action:?}");
        assert!(e.w.try_act(action).is_err(), "{shown}");
        assert_eq!(e.s().session_json(), before, "{shown}");
    };
    reject(ActivateTab { tab: g.clone() });
    reject(CloseWindow { window: gw.clone() });
    reject(NewTab {
        window: gw,
        tab: Default::default(),
    });
    reject(SetZoom {
        tab: a.clone(),
        zoom: f64::NAN,
    });
    reject(SetZoom {
        tab: a.clone(),
        zoom: 9.0,
    });
    reject(SplitTabs {
        tabs: vec![a, g],
        orientation: Orientation::Horizontal,
    });
    reject(SwitchProfile {
        window: w.clone(),
        profile: ProfileId::new("nobody"),
    });
    reject(RestoreClosed {
        id: EntryId::new("ct-none"),
        window: None,
    });
    reject(UndoClear { window: w });
}

#[test]
fn reducers_are_deterministic_and_saved_sessions_reload_identically() {
    let run = || {
        let mut e = Env::new();
        let [a, b] = e.tabs(["a.com", "b.com"]);
        e.pin(&a, TabPin::TILE);
        e.group(&[&b], "G");
        let c = e.tab("c.com");
        e.split(&[&b, &c], Orientation::Vertical);
        let title = Some("Line\nbreak".into());
        e.act(Action::RenameTab {
            tab: c.clone(),
            title,
        });
        e.close(&[&c], false);
        e.w.state
    };
    let one = run();
    assert_eq!(one.session_json(), run().session_json());
    let again = reloaded(&one, common::T0 + 60_000);
    check_invariants(&again);
    let focused = &one.windows[&one.focus_order[0]];
    let shown = focused.active_tab_ids[&focused.profile_id].clone();
    assert_eq!(again.tabs[&shown].last_active_at, common::T0 + 60_000);
    let mut expected = one.clone();
    let tabs = Arc::make_mut(&mut expected.tabs);
    Arc::make_mut(tabs.get_mut(&shown).unwrap()).last_active_at = common::T0 + 60_000;
    assert_eq!(again.session_json(), expected.session_json());
}

#[test]
fn deleting_a_profile_forgets_everything_it_closed() {
    let mut e = Env::new();
    let home = e.win.clone();
    let work = e.profile("Work");
    let mixed = e.w.open();
    e.w.open_tab(&mixed, "personal.com");
    e.switch(&mixed, &work);
    let first = e.w.active(&mixed);
    e.navigate(&first, "work-one.com");
    let second = e.w.open_tab(&mixed, "work-two.com");
    e.group(&[&second], "W");
    e.visit(&work, "https://work-one.com/", "One");
    e.close_win(&mixed);
    let cw = e.s().closed.windows.last().unwrap();
    assert!(cw.tabs.iter().any(|t| t.snapshot.profile_id == work));
    e.switch(&home, &work);
    let gone = e.tab("gone.com");
    e.close(&[&gone], false);
    e.act(Action::DeleteProfile {
        profile: work.clone(),
    });
    let s = e.s();
    assert!(s.closed.tabs.iter().all(|c| c.tab.profile_id != work));
    let kept = s.closed.windows.last().unwrap();
    let n = kept.tabs.len();
    assert!(kept.tabs.iter().all(|t| t.snapshot.profile_id != work));
    assert!(
        kept.groups
            .iter()
            .all(|g| g.tab_indexes.iter().all(|&i| i < n))
    );
    assert!(s.history.is_empty());
    let orphans = &s.persisted.orphaned_profile_data;
    assert!(orphans.iter().any(|p| p == work.as_str()));
    e.reopen(None);
    let tabs = &e.s().tabs;
    assert!(
        tabs.values()
            .all(|t| t.profile_id != work && !t.url.contains("work-"))
    );
    e.check();
}

#[test]
fn session_reload_handles_dock_reopen_cycles_and_collapsed_group_rows() {
    let mut e = Env::new();
    let only = e.active();
    e.navigate(&only, "kept.com");
    let win = e.win.clone();
    e.close_win(&win);
    assert!(e.s().closed.windows.last().unwrap().last_window);
    let mut fresh = e.reload_with(|doc| doc["settings"]["restoreSession"] = json!(false));
    assert!(fresh.s().closed.windows.iter().all(|c| !c.last_window));
    fresh.act(Action::OpenLastWindowOrNew);
    let opened = fresh.s().window_order[0].clone();
    fresh.assert_win_urls(&opened, &[""]);
    e.act(Action::OpenLastWindowOrNew);
    let back = e.s().window_order[0].clone();
    e.assert_win_urls(&back, &["kept.com"]);
    assert_eq!(e.act(Action::OpenLastWindowOrNew).window.unwrap(), back);
    e.check();

    let mut e = Env::new();
    let [a, b] = e.tabs(["a.com", "b.com"]);
    let one = e.group(&[&a, &b], "One");
    let two = e.group(&[&a, &b], "Two");
    let mut looped = e.reload_with(|doc| {
        for g in doc["groups"].as_array_mut().unwrap() {
            let p = if g["id"] == one.as_str() {
                two.as_str()
            } else {
                one.as_str()
            };
            g["parentId"] = json!(p);
        }
    });
    looped.check();
    let any = looped.s().groups.keys().next().cloned().unwrap();
    looped.act(Action::CloseGroup { group: any });
    looped.check();

    let mut e = Env::new();
    let [a, b, c] = e.tabs(["a.com", "b.com", "c.com"]);
    let group = e.group(&[&a, &b], "G");
    e.activate(&a);
    let mut loaded = e.reload_with(|doc| {
        for g in doc["groups"].as_array_mut().unwrap() {
            g["collapsed"] = json!(true);
            g.as_object_mut().unwrap().remove("shownTabIds");
        }
    });
    assert_eq!(loaded.active(), a);
    let shown = Some(std::slice::from_ref(&a));
    assert_eq!(loaded.s().groups[&group].shown_tab_ids.as_deref(), shown);
    loaded.activate(&c);
    assert_eq!(loaded.s().groups[&group].shown_tab_ids.as_deref(), shown);
    loaded.check();
}

#[test]
fn cmd_w_always_unloads_a_top_app_and_closing_beside_it_lands_on_it() {
    let (mut e, app) = Env::with_top_app();
    let other = e.tab("other.com");
    e.activate(&app);
    let closed = e.s().closed.tabs.len();
    e.close(&[&app], false);
    assert_eq!(e.active(), other);
    assert_eq!(e.tab_of(&app).page.kind, PageKind::Asleep);
    assert!(e.tab_of(&app).is_unloaded(), "the page is gone, not asleep");
    assert_eq!(e.s().closed.tabs.len(), closed + 1);
    e.check();

    let (mut e, app) = Env::with_top_app();
    let blank = e.blank();
    let page = e.tab("page.com");
    e.close(&[&blank], false);
    e.activate(&page);
    assert!(e.tab_of(&app).page.has_page());
    e.close(&[&page], false);
    assert!(e.s().windows.contains_key(&e.win));
    assert_eq!(e.active(), app);
    e.check();

    let (mut e, app) = Env::with_top_app();
    let blank = e.blank();
    e.activate(&blank);
    e.close(&[&blank], true);
    assert!(e.s().windows.contains_key(&e.win));
    assert_eq!(e.active(), app);
    e.check();

    let (mut e, app) = Env::with_top_app();
    let other = e.tab("other.com");
    e.activate(&other);
    assert!(e.tab_of(&app).page.has_page());
    let closed = e.s().closed.tabs.len();
    e.act(Action::UnloadTopApp { tab: app.clone() });
    assert_eq!(e.tab_of(&app).page.kind, PageKind::Asleep);
    assert!(e.tab_of(&app).is_pinned() && e.s().closed.tabs.len() == closed + 1);
    assert_eq!(e.active(), other);
    e.check();
}

#[test]
fn a_retired_keep_top_apps_running_setting_no_longer_keeps_a_top_app_loaded() {
    let (mut e, app) = Env::with_top_app();
    e.set("keepTopAppsRunning", true);
    let other = e.tab("other.com");
    e.activate(&app);
    e.close(&[&app], false);
    assert_eq!(e.active(), other);
    assert!(e.tab_of(&app).is_unloaded());
    assert!(!e.s().settings.extra.contains_key("keepTopAppsRunning"));
    e.check();
}

#[test]
fn cycling_and_shortcuts_handle_splits_sleeping_tabs_and_tiles() {
    let split_env = || {
        let mut e = Env::new();
        let first = e.order()[0].clone();
        let [a, b, c] = e.tabs(["a.com", "b.com", "c.com"]);
        e.split(&[&a, &b], Orientation::Horizontal);
        (e, first, a, b, c)
    };
    let (mut e, first, a, b, c) = split_env();
    e.activate(&first);
    let hit = e.step(1);
    assert!(hit == a || hit == b);
    assert_eq!(e.step(1), c);
    assert_eq!(e.select(2), c);
    e.check();

    for sleep_both in [false, true] {
        let (mut e, first, a, b, c) = split_env();
        e.activate(&a);
        e.activate(&b);
        e.activate(&first);
        let targets: &[&TabId] = if sleep_both { &[&a, &b] } else { &[&b] };
        e.sleep(targets);
        assert!(e.tab_of(&b).page.is_asleep() && e.tab_of(&a).page.is_asleep() == sleep_both);
        let hit = e.step(1);
        assert!(hit == b && hit != c);
        e.check();
    }

    let mut e = Env::new();
    let [tile, regular, other] = e.tabs(["tile.com", "regular.com", "other.com"]);
    e.pin(&tile, TabPin::TILE);
    e.split(&[&tile, &regular], Orientation::Horizontal);
    let rows = e.order().len();
    let mut visit = |step: fn(&mut Env, usize) -> TabId| {
        let mut seen = Vec::new();
        for i in 0..rows {
            let active = step(&mut e, i);
            if !seen.contains(&active) {
                seen.push(active);
            }
        }
        seen
    };
    assert_eq!(visit(|e, i| e.select(i)).len(), rows);
    let cycled = visit(|e, _| e.step(1));
    assert_eq!(cycled.len(), rows);
    assert!(cycled.contains(&tile) && cycled.contains(&regular) && cycled.contains(&other));
    e.check();

    let mut e = Env::new();
    let first = e.order()[0].clone();
    let [a, _b] = e.tabs(["a.com", "b.com"]);
    e.activate(&first);
    e.sleep(&[&a]);
    assert_eq!(e.cycle(1).counts, [("tab_steps_to_unloaded", 1)]);
    assert_eq!(e.active(), a);
    assert!(e.cycle(1).counts.is_empty());
    e.check();
}

#[test]
fn cycling_and_shortcuts_handle_collapsed_groups_and_live_folders() {
    let mut e = Env::new();
    let first = e.order()[0].clone();
    let [a, b, c, d] = e.tabs(["a.com", "b.com", "c.com", "d.com"]);
    let group = e.group(&[&b, &c], "G");
    e.collapse(&group);
    e.activate(&first);
    let visited: Vec<TabId> = (0..4).map(|_| e.step(1)).collect();
    assert_eq!(visited, [a, c.clone(), d.clone(), first]);
    e.activate(&c);
    e.cycle(-1);
    assert_eq!(e.step(1), c);
    e.activate(&b);
    assert_eq!(e.step(1), d);
    e.check();

    let mut e = Env::new();
    let first = e.order()[0].clone();
    let [a, hidden, b] = e.tabs(["a.com", "live.com", "b.com"]);
    let (folder_id, item_id, completed) = ("f".into(), "i".into(), false);
    let live_item = Some(LiveItem {
        folder_id,
        item_id,
        completed,
    });
    e.act(Action::SetTabLiveItem {
        tab: hidden.clone(),
        live_item,
        home: None,
    });
    e.activate(&first);
    assert_eq!(e.select(2), b);
    e.activate(&a);
    assert_eq!(e.step(1), b);
    e.activate(&hidden);
    assert_eq!(e.step(1), first);
    e.activate(&hidden);
    assert_eq!(e.step(-1), b);
    e.check();
}

#[test]
fn tabs_at_the_default_page_zoom_follow_it_and_zoomed_sites_keep_theirs() {
    let mut w = World::new();
    let win = w.open();
    let plain = w.open_tab(&win, "plain.com");
    let zoomed = w.open_tab(&win, "zoomed.com");
    let closed_plain = w.open_tab(&win, "closed-plain.com");
    let closed_zoomed = w.open_tab(&win, "closed-zoomed.com");
    w.act(Action::SetZoom {
        tab: zoomed.clone(),
        zoom: 1.5,
    });
    w.act(Action::SetZoom {
        tab: closed_zoomed.clone(),
        zoom: 1.5,
    });
    w.act(Action::CloseTabs {
        tabs: vec![closed_plain, closed_zoomed],
        last_closes_window: false,
    });
    let closed_zooms = |w: &World| {
        let mut zooms: Vec<f64> = w.state.closed.snapshots().map(|t| t.zoom).collect();
        zooms.sort_by(f64::total_cmp);
        zooms
    };
    assert_eq!(closed_zooms(&w), [1.0, 1.5]);
    let zoom_of = |w: &World, tab: &TabId| w.state.tab(tab.as_str()).unwrap().zoom;
    let set_default = |w: &mut World, zoom: f64| {
        w.act(Action::UpdateSettings {
            patch: SettingsPatch::new().set("defaultPageZoom", zoom),
            from_sync: false,
        })
    };
    let changed = set_default(&mut w, 1.25);
    assert!(changed.changes.persists_session());
    assert_eq!(zoom_of(&w, &plain), 1.25);
    assert_eq!(zoom_of(&w, &zoomed), 1.5);
    assert_eq!(
        closed_zooms(&w),
        [1.25, 1.5],
        "closed tabs reopen at the new default"
    );
    let fresh = w.open_tab(&win, "fresh.com");
    assert_eq!(
        zoom_of(&w, &fresh),
        1.25,
        "a new tab starts at the default, not 100%"
    );
    set_default(&mut w, 0.67);
    assert_eq!(zoom_of(&w, &plain), 2.0 / 3.0);
    assert_eq!(zoom_of(&w, &zoomed), 1.5);
    set_default(&mut w, 1.0);
    assert_eq!(zoom_of(&w, &plain), 1.0);
    set_default(&mut w, 3.0);
    assert_eq!(w.state.settings.default_page_zoom, 1.0);
    assert_eq!(zoom_of(&w, &plain), 1.0);
    check_invariants(&w.state);
}

#[test]
fn a_pin_parked_at_the_old_default_page_zoom_comes_back_at_the_new_one() {
    let mut w = World::new();
    let win = w.open();
    let plain = w.open_tab(&win, "plain-pin.com");
    let zoomed = w.open_tab(&win, "zoomed-pin.com");
    for tab in [&plain, &zoomed] {
        w.act(Action::SetPin {
            tab: tab.clone(),
            pin: Some(TabPin::TILE),
        });
    }
    w.act(Action::SetZoom {
        tab: zoomed,
        zoom: 1.5,
    });
    w.act(Action::CloseWindow { window: win });
    let profile = w.default_profile();
    let parked_zooms = |w: &World| {
        let mut zooms: Vec<f64> = w.state.persisted.parked_pins[&profile]
            .tabs
            .iter()
            .map(|parked| parked.snapshot.zoom)
            .collect();
        zooms.sort_by(f64::total_cmp);
        zooms
    };
    assert_eq!(parked_zooms(&w), [1.0, 1.5]);
    w.act(Action::UpdateSettings {
        patch: SettingsPatch::new().set("defaultPageZoom", 1.25),
        from_sync: false,
    });
    assert_eq!(parked_zooms(&w), [1.25, 1.5]);
    check_invariants(&w.state);
}

fn listed_in(e: &Env, profile: &ProfileId) -> Vec<TabId> {
    e.order()
        .into_iter()
        .filter(|t| &e.tab_of(t).profile_id == profile)
        .collect()
}

#[test]
fn tabs_moved_to_another_profile_land_where_new_tabs_do() {
    let positions = [
        NewTabPosition::Top,
        NewTabPosition::Bottom,
        NewTabPosition::NextToCurrent,
    ];
    for personal_first in [false, true] {
        for position in positions {
            let mut e = Env::new();
            let personal = e.w.default_profile();
            let work = e.profile("Work");
            let win = e.win.clone();
            let fill = |e: &mut Env, profile: &ProfileId| {
                e.switch(&win, profile);
                if profile == &personal {
                    e.tabs(["p1.com", "p2.com", "p3.com"]).to_vec()
                } else {
                    let made = e.tabs(["w1.com", "w2.com"]).to_vec();
                    e.activate(&made[0]);
                    made
                }
            };
            let (moving, active_work) = if personal_first {
                let moving = fill(&mut e, &personal);
                (moving, fill(&mut e, &work)[0].clone())
            } else {
                let active_work = fill(&mut e, &work)[0].clone();
                (fill(&mut e, &personal), active_work)
            };
            e.switch(&win, &personal);
            e.set("newTabPosition", position);
            let mut expected = listed_in(&e, &work);
            let arriving = [moving[0].clone(), moving[1].clone()];
            let at = match position {
                NewTabPosition::Top => 0,
                NewTabPosition::Bottom => expected.len(),
                NewTabPosition::NextToCurrent => {
                    expected.iter().position(|t| *t == active_work).unwrap() + 1
                }
            };
            expected.splice(at..at, arriving.iter().cloned());
            e.act(Action::MoveTabsToProfile {
                tabs: arriving.to_vec(),
                profile: work.clone(),
                before: None,
                background: false,
            });
            assert_eq!(
                listed_in(&e, &work),
                expected,
                "{position:?} with personal tabs first: {personal_first}"
            );
            e.check();
        }
    }
}

#[test]
fn a_little_ardia_page_opened_in_another_profile_lands_at_the_top() {
    let mut e = Env::new();
    let personal = e.w.default_profile();
    let work = e.profile("Work");
    let win = e.win.clone();
    e.switch(&win, &work);
    e.tabs(["w1.com", "w2.com"]);
    e.switch(&win, &personal);
    e.tabs(["p1.com", "p2.com"]);
    e.set("newTabPosition", NewTabPosition::Top);
    let little = e.open_win(WindowKind::LittleArdia, Some(personal.clone()), "link.com");
    e.switch(&little, &work);
    let page = e.w.active(&little);
    e.promote_little(&little);
    assert_eq!(e.win().profile_id, work);
    assert_eq!(listed_in(&e, &work).first(), Some(&page));
    let back = e.open_win(WindowKind::LittleArdia, Some(personal.clone()), "back.com");
    let page = e.w.active(&back);
    e.promote_little(&back);
    assert_eq!(e.win().profile_id, personal);
    assert_eq!(listed_in(&e, &personal).first(), Some(&page));
    e.check();
}

fn regular_in(e: &Env, profile: &ProfileId) -> Vec<TabId> {
    listed_in(e, profile)
        .into_iter()
        .filter(|t| !e.s().in_pinned_container(t.as_str()))
        .collect()
}

#[test]
fn a_pinned_tab_moved_first_doesnt_steer_where_the_regular_tabs_land() {
    let mut e = Env::new();
    let personal = e.w.default_profile();
    let work = e.profile("Work");
    let win = e.win.clone();
    e.switch(&win, &work);
    e.tabs(["w1.com", "w2.com"]);
    e.switch(&win, &personal);
    let [pinned, regular] = e.tabs(["pinned.com", "regular.com"]);
    e.pin(&pinned, TabPin::Row);
    e.set("newTabPosition", NewTabPosition::Bottom);
    let mut expected = regular_in(&e, &work);
    expected.push(regular.clone());
    e.act(Action::MoveTabsToProfile {
        tabs: vec![pinned.clone(), regular],
        profile: work.clone(),
        before: None,
        background: false,
    });
    assert_eq!(e.tab_of(&pinned).profile_id, work);
    assert!(e.s().in_pinned_container(pinned.as_str()));
    assert_eq!(regular_in(&e, &work), expected);
    e.check();
}

#[test]
fn a_batch_from_two_windows_keeps_its_order_in_each_window() {
    let mut e = Env::new();
    let personal = e.w.default_profile();
    let work = e.profile("Work");
    let win = e.win.clone();
    e.switch(&win, &work);
    e.tabs(["w1.com", "w2.com"]);
    e.switch(&win, &personal);
    let [a1, a2] = e.tabs(["a1.com", "a2.com"]);
    let other = e.open_win(WindowKind::Main, Some(personal.clone()), "b0.com");
    let b1 = e.w.open_tab(&other, "b1.com");
    e.set("newTabPosition", NewTabPosition::Top);
    e.act(Action::MoveTabsToProfile {
        tabs: vec![a1.clone(), b1.clone(), a2.clone()],
        profile: work.clone(),
        before: None,
        background: true,
    });
    assert_eq!(e.tab_of(&b1).profile_id, work);
    assert_eq!(regular_in(&e, &work)[..2], [a1, a2]);
    e.check();
}

#[test]
fn collapsed_outer_numbers_each_kept_row_once_including_nested_splits() {
    for folded in [false, true] {
        let mut e = Env::new();
        let [a, b, c, d, f, last] =
            e.tabs(["a.com", "b.com", "c.com", "d.com", "f.com", "last.com"]);
        let outer = e.group(&[&a, &b, &c, &d, &f], "Outer");
        let inner = e.group(&[&b, &c, &d, &f], "Inner");
        e.split(&[&c, &d], Orientation::Horizontal);
        if folded {
            e.collapse(&inner);
        }
        e.activate(&f);
        e.collapse(&outer);
        e.activate(&d);
        e.activate(&last);
        let header = e.index_of(&a);
        assert_eq!(e.select(header + 1), d);
        assert_eq!(e.select(header + 2), f);
        assert_eq!(e.select(header + 3), last);
        e.check();
    }
}

#[test]
fn collapsed_outer_closes_toward_the_next_visible_row_across_inner_boundaries() {
    for (setting, index, expected) in [
        (AfterClosingTab::TabBelow, 2, 3),
        (AfterClosingTab::TabAbove, 1, 0),
    ] {
        let mut e = Env::new();
        e.set("afterClosingTab", setting);
        let tabs = e.tabs(["a.com", "b.com", "c.com", "d.com"]);
        let outer = e.group(&tabs.iter().collect::<Vec<_>>(), "Outer");
        e.group(&[&tabs[1], &tabs[2]], "Inner");
        e.collapse(&outer);
        for tab in &tabs {
            e.activate(tab);
        }
        e.activate(&tabs[index]);
        e.close(&[&tabs[index]], false);
        assert_eq!(e.active(), tabs[expected]);
        e.check();
    }
}

#[test]
fn folding_the_parent_carries_over_rows_kept_in_a_folded_descendant() {
    let mut e = Env::new();
    let [a, b, c, d] = e.tabs(["a.com", "b.com", "c.com", "d.com"]);
    let outer = e.group(&[&a, &b, &c, &d], "Outer");
    let inner = e.group(&[&b, &c], "Inner");
    e.activate(&b);
    e.collapse(&inner);
    e.activate(&a);
    e.collapse(&outer);
    assert_eq!(e.select(e.index_of(&a) + 2), b);
    e.check();
}
