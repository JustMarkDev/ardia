use crate::common::{World, check_invariants};
use ardia_state::actions::{Action, NewTab, Outcome, PageUpdate};
use ardia_state::closed::ParkedPins;
use ardia_state::groups::TabGroup;
use ardia_state::ids::SplitId;
use ardia_state::model::{Orientation, TabPin};
use ardia_state::persistence::DataDir;
use ardia_state::persistence::session::{LoadOptions, load, session_from_doc};
use ardia_state::settings::SettingsPatch;
use ardia_state::splits::{SplitSlot, SplitView};
use ardia_state::tabs::Tab;
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, GroupId, IdGen, ProfileId, TabId, WindowId};
use serde_json::{Value, json};
use std::sync::Arc;

type ParkTab<'a> = (&'a str, &'a str, Option<&'a str>, Option<&'a str>);
type ParkGroup<'a> = (&'a str, &'a str, Option<&'a str>);
type ParkSplit<'a> = (&'a str, &'a [&'a str]);

fn tile<'a>(id: &'a str, host: &'a str) -> ParkTab<'a> {
    (id, host, Some("tile"), None)
}

fn row<'a>(id: &'a str, host: &'a str) -> ParkTab<'a> {
    (id, host, Some("row"), None)
}

fn mem<'a>(id: &'a str, host: &'a str, group: &'a str) -> ParkTab<'a> {
    (id, host, None, Some(group))
}

fn grp<'a>(id: &'a str, name: &'a str) -> ParkGroup<'a> {
    (id, name, None)
}

fn sub<'a>(id: &'a str, name: &'a str, parent: &'a str) -> ParkGroup<'a> {
    (id, name, Some(parent))
}

fn url(host: &str) -> String {
    format!("https://{host}/")
}

fn strip_host(u: &str) -> String {
    u.trim_start_matches("https://")
        .trim_end_matches('/')
        .to_owned()
}

fn ids(tabs: &[&TabId]) -> Vec<TabId> {
    tabs.iter().map(|t| (*t).clone()).collect()
}

fn ptab_json(profile: &ProfileId, (id, host, pin, group): ParkTab<'_>) -> Value {
    let full = url(host);
    json!({
        "id": id, "url": full, "pinnedUrl": full, "profileId": profile.as_str(),
        "pin": pin.map(|p| json!({ "as": p })), "groupId": group,
    })
}

fn park_for(
    w: &mut World,
    profile: &ProfileId,
    tabs: &[ParkTab<'_>],
    groups: &[ParkGroup<'_>],
    splits: &[ParkSplit<'_>],
) {
    let tabs_j: Vec<Value> = tabs.iter().map(|t| ptab_json(profile, *t)).collect();
    let grp_j = |(id, name, p): &ParkGroup<'_>| json!({ "id": id, "name": name, "icon": null, "color": null, "collapsed": false, "parentId": p });
    let groups_j: Vec<Value> = groups.iter().map(grp_j).collect();
    let mut doc = json!({ "tabs": tabs_j, "groups": groups_j });
    if !splits.is_empty() {
        let sp_j = |(ori, panes): &ParkSplit<'_>| {
            let slots: Vec<Value> = panes
                .iter()
                .map(|id| json!({ "size": 0.5, "tabId": id }))
                .collect();
            json!({ "orientation": ori, "slots": slots })
        };
        doc["splits"] = Value::Array(splits.iter().map(sp_j).collect());
    }
    let park: ParkedPins = serde_json::from_value(doc).unwrap();
    Arc::make_mut(&mut w.state.persisted)
        .parked_pins
        .insert(profile.clone(), park);
}

fn parked_urls<'a>(state: &'a BrowserState, profile: &ProfileId) -> Vec<&'a str> {
    let tabs = &state.persisted.parked_pins[profile].tabs;
    tabs.iter().map(|t| t.snapshot.url.as_str()).collect()
}

fn hydrate_session(patch: Value) -> BrowserState {
    let mut doc = World::new().state.to_session_value();
    doc["windowOrder"] = json!(["w1"]);
    doc["focusedWindowId"] = json!("w1");
    for (k, v) in patch.as_object().unwrap() {
        doc[k] = v.clone();
    }
    let obj = doc.as_object().unwrap().clone();
    let (data, dropped) = session_from_doc(obj, LoadOptions::default());
    assert_eq!(dropped, 0);
    let (state, discarded) = BrowserState::hydrate(data, 1_795_000_000_000);
    assert_eq!(discarded, 0);
    state
}

fn win_doc(id: &str, profile: &str, tab: &str, created_at: i64) -> Value {
    json!({
        "id": id, "kind": "main", "profileId": profile,
        "tabIds": [tab], "activeTabIds": { profile: tab },
        "frame": [0, 0, 800, 600], "createdAt": created_at
    })
}

fn tab_doc(id: &str, win: &str, profile: &str, host: &str, pin: Option<&str>) -> Value {
    let full = url(host);
    json!({
        "id": id, "windowId": win, "profileId": profile, "url": full, "title": id,
        "pin": pin.map(|p| json!({ "as": p })), "pinnedUrl": pin.map(|_| &full),
        "page": {"kind": "idle"}, "createdAt": 1, "lastActiveAt": 2
    })
}

struct Harness {
    w: World,
    win: WindowId,
    work: ProfileId,
}

impl Harness {
    fn plain() -> Self {
        let mut w = World::new();
        let (win, work) = (w.open(), w.default_profile());
        Self { w, win, work }
    }

    fn work(switch: bool) -> Self {
        let mut w = World::new();
        let (work, win) = (w.create_profile("Work"), w.open());
        let mut h = Self { w, win, work };
        if switch {
            h.switch_work();
        }
        h
    }

    fn s(&self) -> &BrowserState {
        &self.w.state
    }

    fn htab(&mut self, host: &str) -> TabId {
        let win = self.win.clone();
        self.w.open_tab(&win, &url(host))
    }

    fn htabs<const N: usize>(&mut self, hosts: [&str; N]) -> [TabId; N] {
        hosts.map(|h| self.htab(h))
    }

    fn reopen_win(&mut self) {
        self.win = self.w.open();
    }

    fn open_work_tile_win(&mut self, host: &str) -> WindowId {
        let (profile, url) = (Some(self.work.clone()), Some(url(host)));
        let a = Action::OpenWindow {
            kind: WindowKind::Main,
            profile,
            url,
            frame: None,
        };
        let win = self.w.act(a).window.unwrap();
        let pin = self.s().windows[&win].tab_ids[0].clone();
        self.pin(&pin, TabPin::TILE);
        win
    }

    fn open_bg(
        &mut self,
        host: &str,
        profile: &ProfileId,
        pin: Option<TabPin>,
        after: Option<TabId>,
    ) -> TabId {
        let tab = NewTab {
            url: Some(url(host)),
            profile: Some(profile.clone()),
            pin,
            after,
            background: true,
            ..Default::default()
        };
        let window = self.win.clone();
        self.w.act(Action::NewTab { window, tab }).tab.unwrap()
    }

    fn work_bg(&mut self, host: &str, pin: Option<TabPin>) -> TabId {
        let profile = self.work.clone();
        self.open_bg(host, &profile, pin, None)
    }

    fn switch_work(&mut self) -> Outcome {
        let (window, profile) = (self.win.clone(), self.work.clone());
        self.w.act(Action::SwitchProfile { window, profile })
    }

    fn adopt(&mut self) {
        self.switch_work();
        assert!(!self.has_parked());
    }

    fn pin(&mut self, tab: &TabId, pin: TabPin) {
        let (tab, pin) = (tab.clone(), Some(pin));
        self.w.act(Action::SetPin { tab, pin });
    }

    fn pin_all(&mut self, tabs: &[&TabId], pin: TabPin) {
        for tab in tabs {
            self.pin(tab, pin.clone());
        }
    }

    fn folder(&mut self, tabs: &[&TabId], name: &str) -> GroupId {
        let a = Action::GroupTabs {
            tabs: ids(tabs),
            name: name.into(),
            pinned: true,
        };
        let group = self.w.act(a).group.unwrap();
        assert!(self.s().groups[&group].pinned);
        group
    }

    fn split(&mut self, tabs: &[&TabId], orientation: Orientation) {
        let tabs = ids(tabs);
        self.w.act(Action::SplitTabs { tabs, orientation });
    }

    fn arrange(&mut self, tabs: Vec<TabId>) {
        let (window, moved) = (self.win.clone(), tabs.clone());
        let a = Action::ArrangeTabs {
            window,
            tabs,
            moved,
        };
        self.w.act(a);
    }

    fn patch_settings(&mut self, patch: SettingsPatch) {
        let a = Action::UpdateSettings {
            patch,
            from_sync: false,
        };
        self.w.act(a);
    }

    fn tab_keys(&mut self, pairs: &[(&TabId, &str)]) {
        let map = Arc::make_mut(&mut self.w.state.tabs);
        for (tab, key) in pairs {
            Arc::make_mut(map.get_mut(*tab).unwrap()).pin_key = Some((*key).into());
        }
    }

    fn group_keys(&mut self, pairs: &[(&GroupId, &str)]) {
        let map = Arc::make_mut(&mut self.w.state.groups);
        for (group, key) in pairs {
            Arc::make_mut(map.get_mut(*group).unwrap()).pin_key = Some((*key).into());
        }
    }

    fn insert_split(&mut self, id: &str, orientation: Orientation, tabs: &[&TabId]) {
        let pane = |t: &&TabId| SplitSlot::Pane {
            size: 0.5,
            tab_id: (*t).clone(),
        };
        let slots = tabs.iter().map(pane).collect();
        let split = SplitView::new(SplitId::new(id), self.win.clone(), orientation, slots);
        Arc::make_mut(&mut self.w.state.splits).insert(split.id.clone(), Arc::new(split));
    }

    fn park(&mut self, tabs: &[ParkTab<'_>], groups: &[ParkGroup<'_>], splits: &[ParkSplit<'_>]) {
        let profile = self.work.clone();
        park_for(&mut self.w, &profile, tabs, groups, splits);
    }

    fn park_tabs(&mut self, tabs: &[ParkTab<'_>]) {
        self.park(tabs, &[], &[]);
    }

    fn park_tree(&mut self, tabs: &[ParkTab<'_>], groups: &[ParkGroup<'_>]) {
        self.park(tabs, groups, &[]);
    }

    fn close_win(&mut self, win: &WindowId) {
        let window = win.clone();
        self.w.act(Action::CloseWindow { window });
    }

    fn close_this(&mut self) {
        let win = self.win.clone();
        self.close_win(&win);
    }

    fn named(&self, name: &str) -> Arc<TabGroup> {
        let pred = |g: &&Arc<TabGroup>| g.window_id == self.win && g.name == name;
        self.s().groups.values().find(pred).cloned().unwrap()
    }

    fn hosts(&self, tabs: &[TabId]) -> Vec<String> {
        tabs.iter()
            .map(|t| strip_host(&self.s().tabs[t].url))
            .collect()
    }

    fn group_hosts(&self, group: &GroupId) -> Vec<String> {
        self.hosts(&self.s().groups[group].tab_ids)
    }

    fn named_hosts(&self, name: &str) -> Vec<String> {
        self.hosts(&self.named(name).tab_ids)
    }

    fn profile_tabs(&self, profile: &ProfileId) -> impl Iterator<Item = &Tab> {
        let ids = &self.s().windows[&self.win].tab_ids;
        ids.iter()
            .map(|id| self.s().tabs[id].as_ref())
            .filter(move |t| t.profile_id == *profile)
    }

    fn pinned_hosts(&self, profile: &ProfileId, pin: Option<TabPin>) -> Vec<String> {
        let want = |t: &&Tab| {
            pin.as_ref()
                .map_or_else(|| t.is_pinned(), |w| t.pin.as_ref() == Some(w))
        };
        self.profile_tabs(profile)
            .filter(want)
            .map(|t| strip_host(&t.url))
            .collect()
    }

    fn has_pin(&self, pin: TabPin, host: &str) -> bool {
        self.pinned_hosts(&self.work, Some(pin))
            .iter()
            .any(|h| h == host)
    }

    fn has_parked(&self) -> bool {
        self.s().persisted.parked_pins.contains_key(&self.work)
    }

    fn check(&self) {
        check_invariants(self.s());
    }
}

#[test]
fn a_pinned_folder_alone_is_parked_with_the_last_window_and_comes_back() {
    let mut h = Harness::plain();
    let [a, b] = h.htabs(["a.com", "b.com"]);
    h.folder(&[&a, &b], "Work");
    h.close_this();
    let park = &h.s().persisted.parked_pins[&h.work];
    assert_eq!((park.groups.len(), park.tabs.len()), (1, 2));
    h.reopen_win();
    assert!(h.named("Work").pinned && h.named_hosts("Work") == ["a.com", "b.com"]);
    assert!(h.s().persisted.parked_pins.is_empty());
    h.check();
}

#[test]
fn a_parked_pin_comes_back_at_its_home_not_where_it_wandered() {
    let mut h = Harness::plain();
    let pin = h.htab("home.com");
    let commit = |h: &mut Harness, u: &str, t: &str| {
        let (url, title, loading) = (Some(u.into()), Some(t.into()), Some(false));
        let update = PageUpdate {
            url,
            title,
            loading,
            ..Default::default()
        };
        let tab = pin.clone();
        h.w.act(Action::UpdatePage { tab, update });
    };
    commit(&mut h, "https://home.com/", "Home Page");
    h.pin(&pin, TabPin::Row);
    let (profile, url, title) = (
        h.work.clone(),
        "https://home.com/".into(),
        "Home Page".into(),
    );
    let visit = Action::RecordVisit {
        profile,
        url,
        title,
        favicon: None,
    };
    h.w.act(visit);
    commit(&mut h, "https://home.com/away", "Away");
    h.close_this();
    let parked = &h.s().persisted.parked_pins[&h.work].tabs[0];
    assert_eq!(parked.snapshot.url, "https://home.com/");
    assert_eq!(parked.snapshot.title, "Home Page");
    assert_eq!(parked.restore_from, None);
    h.reopen_win();
    let back =
        h.w.order(&h.win)
            .into_iter()
            .find(|t| h.s().tabs[t].is_pinned())
            .unwrap();
    assert_eq!(h.s().tabs[&back].url, "https://home.com/");
    h.check();
}

#[test]
fn a_pinned_split_is_parked_with_its_window_and_comes_back_a_split() {
    let mut h = Harness::plain();
    let [_a, b, c] = h.htabs(["a.com", "b.com", "c.com"]);
    h.split(&[&b, &c], Orientation::Vertical);
    for t in [&b, &c] {
        if !h.s().tabs[t].is_pinned() {
            h.pin(t, TabPin::Row);
        }
    }
    assert!(h.s().split_of(b.as_str()).is_some());
    h.close_this();
    let park = &h.s().persisted.parked_pins[&h.work];
    assert_eq!(park.splits.as_ref().map(Vec::len), Some(1));
    h.reopen_win();
    let splits = &h.s().splits;
    let split = splits.values().find(|s| s.window_id == h.win).unwrap();
    assert_eq!(split.orientation, Orientation::Vertical);
    let panes = split.tab_ids();
    assert_eq!(h.hosts(&panes), ["b.com", "c.com"]);
    let order = h.w.order(&h.win);
    let at = |t: &TabId| order.iter().position(|x| x == t).unwrap();
    assert_eq!(at(&panes[0]).abs_diff(at(&panes[1])), 1);
    h.check();
}

#[test]
fn closing_the_last_window_parks_the_pinned_tree_and_the_next_window_takes_it_back_nested() {
    let mut h = Harness::plain();
    let [o1, i1, i2, o2] = h.htabs(["o1.com", "i1.com", "i2.com", "o2.com"]);
    let outer = h.folder(&[&o1, &i1, &i2, &o2], "Outer");
    let inner = h.folder(&[&i1, &i2], "Inner");
    let (group, before, parent) = (inner.clone(), Some(o2), Some(outer.clone()));
    let mv = Action::MoveGroup {
        group,
        before,
        pinned: true,
        parent,
    };
    h.w.act(mv);
    assert_eq!(h.s().groups[&inner].parent_id.as_ref(), Some(&outer));
    h.close_this();
    let park = &h.s().persisted.parked_pins[&h.work];
    let by_name = |n: &str| park.groups.iter().find(|g| g.name == n).unwrap();
    let outer_id = by_name("Outer").id.as_str();
    assert_eq!(by_name("Inner").parent_id.as_deref(), Some(outer_id));
    assert_eq!(by_name("Outer").parent_id, None);
    h.reopen_win();
    let outer_id = h.named("Outer").id.clone();
    assert_eq!(h.named("Inner").parent_id.as_ref(), Some(&outer_id));
    assert_eq!(h.named_hosts("Inner"), ["i1.com", "i2.com"]);
    assert_eq!(
        h.named_hosts("Outer"),
        ["o1.com", "i1.com", "i2.com", "o2.com"]
    );
    assert!(h.s().persisted.parked_pins.is_empty());
    h.check();
}

#[test]
fn a_parked_split_naming_one_pin_twice_does_not_come_back() {
    let mut w = World::new();
    let profile = w.default_profile();
    let tabs = [row("p1", "a.com"), row("p2", "b.com")];
    let sp = [("horizontal", &["p1", "p1"][..])];
    park_for(&mut w, &profile, &tabs, &[], &sp);
    let next = w.open();
    assert!(w.state.splits.values().all(|s| s.window_id != next));
    check_invariants(&w.state);
}

#[test]
fn actions_entering_profile_adopt_parked_pins_when_unpinned_tab_exists() {
    let mut h = Harness::work(false);
    let loose = h.work_bg("loose.work", None);
    let tabs = [
        tile("t1", "mail.work"),
        row("r1", "docs.work"),
        mem("g1t1", "in-folder.work", "g1"),
    ];
    h.park_tree(&tabs, &[grp("g1", "Projects")]);
    h.adopt();
    assert!(
        h.profile_tabs(&h.work)
            .any(|t| t.id == loose && t.pin.is_none())
    );
    assert!(h.has_pin(TabPin::TILE, "mail.work") && h.has_pin(TabPin::Row, "docs.work"));
    assert!(h.named("Projects").pinned && h.named_hosts("Projects") == ["in-folder.work"]);
    h.check();

    let mut h = Harness::work(false);
    let moving = h.htab("moving.example");
    h.work_bg("existing-loose.work", None);
    h.park_tabs(&[row("r1", "pinned.work")]);
    let (tabs, profile) = (vec![moving], h.work.clone());
    h.w.act(Action::MoveTabsToProfile {
        tabs,
        profile,
        before: None,
        background: false,
    });
    assert!(!h.has_parked() && h.has_pin(TabPin::Row, "pinned.work"));
    h.check();

    let mut h = Harness::work(false);
    let loose = h.work_bg("loose.work", None);
    h.park_tabs(&[tile("t1", "mail.work")]);
    h.w.act(Action::ActivateTab { tab: loose });
    assert!(!h.has_parked() && h.has_pin(TabPin::TILE, "mail.work"));
    h.check();
}

#[test]
fn closing_window_with_pins_then_opening_unpinned_tab_in_other_window_recovers_on_switch() {
    let mut h = Harness::work(false);
    let win_b = h.open_work_tile_win("app.work");
    h.close_win(&win_b);
    assert!(h.has_parked());
    h.work_bg("loose.work", None);
    assert!(h.has_parked());
    h.adopt();
    assert!(h.has_pin(TabPin::TILE, "app.work"));
    h.check();
}

fn session_with_parked_shared_apps() -> Value {
    let personal = ProfileId::default_profile();
    let mut session = json!({
        "profiles": {
            "default": {"id": "default", "name": "Personal", "color": "plum", "createdAt": 0, "shareTopApps": true},
            "work": {"id": "work", "name": "Work", "color": "blue", "createdAt": 1, "dataId": "default", "shareTopApps": true}
        },
        "profileOrder": ["default", "work"],
        "topAppsMerged": "default,work",
        "windows": [win_doc("w1", "work", "active", 1)],
        "tabs": [
            tab_doc("active", "w1", "work", "release.test", None),
            tab_doc("background", "w1", "default", "other.test", None)
        ],
        "parkedPins": {"default": {"tabs": [
            ptab_json(&personal, tile("app", "mail.test")),
            ptab_json(&personal, row("row", "docs.test"))
        ], "groups": []}}
    });
    session["windows"][0]["tabIds"] = json!(["active", "background"]);
    session
}

fn shared_work(session: Value) -> Harness {
    Harness {
        w: World::from_state(hydrate_session(session)),
        win: WindowId::new("w1"),
        work: ProfileId::new("work"),
    }
}

#[test]
fn a_parked_shared_tile_keeps_the_latest_home_icon_after_the_holder_closes() {
    check_parked_home_icon(false);
    check_parked_home_icon(true);
}

fn check_parked_home_icon(split: bool) {
    let mut session = session_with_parked_shared_apps();
    session["windows"][0]["tabIds"] = json!(["active"]);
    session["tabs"].as_array_mut().unwrap().truncate(1);
    session["parkedPins"] = json!({});
    let mut h = shared_work(session);
    let tile = h.htab("mail.test");
    let update = |icon: &str| Action::UpdatePage {
        tab: tile.clone(),
        update: PageUpdate {
            favicon: Some(Some(icon.into())),
            ..Default::default()
        },
    };
    h.w.act(update("https://mail.test/old.ico"));
    h.pin(&tile, TabPin::TILE);
    let personal = ProfileId::default_profile();
    let parked = &h.s().persisted.parked_pins[&personal].tabs[0];
    assert_eq!(
        parked
            .snapshot
            .pinned_favicon
            .as_ref()
            .unwrap()
            .icon
            .as_deref(),
        Some("https://mail.test/old.ico")
    );
    if split {
        let chat = h.htab("chat.test");
        h.pin(&chat, TabPin::TILE);
        h.split(&[&tile, &chat], Orientation::Horizontal);
        assert!(h.s().split_of(tile.as_str()).is_some());
    }
    h.w.act(update("https://mail.test/new.ico"));
    let latest = h.s().tabs[&tile].pinned_favicon.clone().unwrap();
    assert_eq!(latest.icon.as_deref(), Some("https://mail.test/new.ico"));
    let parked = &h.s().persisted.parked_pins[&personal].tabs;
    let mail = parked
        .iter()
        .find(|p| p.id == h.s().tabs[&tile].pin_key())
        .unwrap();
    assert_eq!(mail.snapshot.pinned_favicon.as_ref(), Some(&latest));
    h.close_this();
    h.w.act(Action::OpenWindow {
        kind: WindowKind::Main,
        profile: Some(personal.clone()),
        url: None,
        frame: None,
    });
    let adopted = h
        .s()
        .tabs
        .values()
        .find(|t| t.profile_id == personal && t.pin_home() == "https://mail.test/")
        .unwrap();
    assert_eq!(adopted.pinned_favicon.as_ref(), Some(&latest));
    h.check();
}

#[test]
fn shared_top_apps_are_visible_before_visiting_a_restored_background_space() {
    let personal = ProfileId::default_profile();
    let mut h = shared_work(session_with_parked_shared_apps());
    let check = |h: &Harness| {
        let w = &h.s().windows[&h.win];
        assert_eq!(w.profile_id, h.work);
        assert_eq!(w.active_tab_ids[&h.work].as_str(), "active");
        assert_eq!(h.pinned_hosts(&h.work, None), ["mail.test"]);
        assert!(h.has_pin(TabPin::TILE, "mail.test"));
        h.check();
    };
    check(&h);
    h.w.act(Action::SwitchProfile {
        window: h.win.clone(),
        profile: personal.clone(),
    });
    assert_eq!(h.w.active(&h.win).as_str(), "background");
    assert_eq!(h.pinned_hosts(&personal, Some(TabPin::TILE)), ["mail.test"]);
    assert_eq!(h.pinned_hosts(&personal, Some(TabPin::Row)), ["docs.test"]);
    h.switch_work();
    check(&h);
}

#[test]
fn reopening_a_window_recovers_missing_shared_apps_alongside_a_private_row() {
    let mut h = shared_work(session_with_parked_shared_apps());
    h.close_this();
    h.park_tabs(&[row("local", "local.test")]);
    h.win = h.w.act(Action::OpenLastWindowOrNew).window.unwrap();
    assert!(h.has_pin(TabPin::Row, "local.test"));
    assert!(h.has_pin(TabPin::TILE, "mail.test"));
    h.check();
}

fn sync_unpin_tile(w: &mut World, profile: &ProfileId) {
    let is_tile = |t: &&Arc<Tab>| &t.profile_id == profile && t.pin == Some(TabPin::TILE);
    let tab = w.state.tabs.values().find(is_tile).unwrap().id.clone();
    ardia_state::sync_writes::from_sync(|| w.act(Action::SetPin { tab, pin: None }));
}

#[test]
fn undo_close_preserves_a_synced_unpin_beside_a_private_row() {
    let mut h = shared_work(session_with_parked_shared_apps());
    let row = h.htab("local.test");
    h.pin(&row, TabPin::Row);
    sync_unpin_tile(&mut h.w, &h.work);
    h.close_this();
    let closed = h.s().clone();
    let id = closed.closed.windows.last().unwrap().id.clone();
    for action in [
        Action::ReopenClosed { window: None },
        Action::RestoreClosed { id, window: None },
    ] {
        h.w = World::from_state(closed.clone());
        h.win = h.w.act(action).window.unwrap();
        assert_eq!(h.pinned_hosts(&h.work, None), ["local.test"]);
        assert_eq!(
            h.pinned_hosts(&ProfileId::default_profile(), Some(TabPin::TILE)),
            ["mail.test"]
        );
        h.check();
    }
}

#[test]
fn reopening_shared_apps_respects_a_synced_unpin_in_an_open_space() {
    let mut session = session_with_parked_shared_apps();
    session["profiles"]["other"] = json!({
        "id": "other", "name": "Other", "color": "blue", "createdAt": 2,
        "dataId": "default", "shareTopApps": true
    });
    session["profileOrder"] = json!(["default", "work", "other"]);
    let mut personal_active = session.clone();
    personal_active["windows"][0]["profileId"] = json!("default");
    personal_active["windows"][0]["activeTabIds"]["default"] = json!("background");
    for (initial, active) in [(session, "work"), (personal_active, "default")] {
        let initial = hydrate_session(initial);
        for name in ["other", "work"] {
            let mut w = World::from_state(initial.clone());
            let profile = ProfileId::new(name);
            w.act(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: Some(profile.clone()),
                url: None,
                frame: None,
            });
            w.act(Action::CloseWindow {
                window: WindowId::new("w1"),
            });
            sync_unpin_tile(&mut w, &profile);
            let closed = w.state.clone();
            let id = closed.closed.windows.last().unwrap().id.clone();
            for action in [
                Action::ReopenClosed { window: None },
                Action::RestoreClosed { id, window: None },
            ] {
                w.state = closed.clone();
                let restored = w.act(action).window.unwrap();
                assert_eq!(w.state.windows.len(), 2);
                assert_eq!(w.state.windows[&restored].profile_id.as_str(), active);
                assert!(
                    w.state
                        .tabs
                        .values()
                        .all(|t| t.profile_id != profile || t.pin != Some(TabPin::TILE)),
                    "{name} with {active} active"
                );
                check_invariants(&w.state);
            }
        }
    }
}

#[test]
fn shared_apps_prefer_a_live_destination_in_another_restored_window() {
    let mut session = session_with_parked_shared_apps();
    session["windowOrder"] = json!(["w1", "w2"]);
    let mut second = win_doc("w2", "work", "second", 2);
    second["tabIds"] = json!(["app", "second"]);
    session["windows"].as_array_mut().unwrap().push(second);
    session["tabs"].as_array_mut().unwrap().extend([
        tab_doc("app", "w2", "default", "current.test", Some("tile")),
        tab_doc("second", "w2", "work", "second.test", None),
    ]);
    let personal = ProfileId::default_profile();
    session["parkedPins"]["default"]["tabs"][1] = ptab_json(&personal, tile("extra", "extra.test"));
    let state = hydrate_session(session);
    assert_eq!(state.windows.len(), 2);
    assert_eq!(state.tabs["app"].pin_home(), "https://current.test/");
    for window in state.windows.values() {
        let mut homes: Vec<_> = window
            .tab_ids
            .iter()
            .map(|id| &state.tabs[id])
            .filter(|t| t.profile_id == personal && t.pin == Some(TabPin::TILE))
            .map(|t| t.pin_home())
            .collect();
        homes.sort_unstable();
        assert_eq!(homes, ["https://current.test/", "https://extra.test/"]);
    }
    check_invariants(&state);
}

#[test]
fn a_parked_copy_does_not_replace_a_live_top_app_or_reach_an_independent_space() {
    let mut session = session_with_parked_shared_apps();
    let mut independent = session.clone();
    independent["profiles"]["work"]["shareTopApps"] = json!(false);
    let isolated = hydrate_session(independent);
    assert_eq!(isolated.tabs.len(), 2);
    assert!(isolated.persisted.parked_pins.contains_key("default"));

    session["windows"][0]["tabIds"] = json!(["app", "active", "background"]);
    let live = tab_doc("app", "w1", "work", "current.test", Some("tile"));
    session["tabs"].as_array_mut().unwrap().push(live);
    let h = shared_work(session);
    assert_eq!(
        h.s().tabs["app"].pinned_url.as_deref(),
        Some("https://current.test/")
    );
    assert_eq!(
        h.pinned_hosts(&h.work, Some(TabPin::TILE)),
        ["current.test"]
    );
    assert_eq!(
        h.pinned_hosts(&ProfileId::default_profile(), Some(TabPin::TILE)),
        ["mail.test"]
    );
    h.check();
}

#[test]
fn hydrate_adopts_stranded_pins_and_merges_multi_window_pins_on_fresh_launch() {
    let work = ProfileId::new("work");
    let state = hydrate_session(json!({
        "profiles": {
            "default": {"id": "default", "name": "Personal", "color": "plum", "icon": null, "createdAt": 0},
            "work": {"id": "work", "name": "Work", "color": "blue", "icon": null, "createdAt": 1}
        },
        "profileOrder": ["default", "work"],
        "windows": [win_doc("w1", "work", "t1", 1)],
        "lastProfileId": "work",
        "tabs": [tab_doc("t1", "w1", "work", "loose.work", None)],
        "parkedPins": { "work": { "tabs": [ptab_json(&work, tile("p1", "mail.work"))], "groups": [] } }
    }));
    assert!(!state.persisted.parked_pins.contains_key(&work));
    let w1 = &state.windows[&WindowId::new("w1")];
    let ok = |id: &TabId| {
        let t = &state.tabs[id];
        t.profile_id == work && t.pin == Some(TabPin::TILE) && t.url == "https://mail.work/"
    };
    assert!(w1.tab_ids.iter().any(ok));
    check_invariants(&state);

    let state = hydrate_session(json!({
        "settings": {"restoreSession": false},
        "settingsMeta": {"chosen": ["restoreSession"], "inferred": []},
        "windows": [win_doc("w1", "default", "t1", 1), win_doc("w2", "default", "t2", 2)],
        "windowOrder": ["w1", "w2"],
        "tabs": [
            tab_doc("t1", "w1", "default", "one.example", Some("tile")),
            tab_doc("t2", "w2", "default", "two.example", Some("row"))
        ]
    }));
    let urls = parked_urls(&state, &ProfileId::new("default"));
    assert!(urls.contains(&"https://one.example/") && urls.contains(&"https://two.example/"));
    check_invariants(&state);
}

#[test]
fn adopt_parked_pins_skips_pin_keys_already_held_in_the_window() {
    let mut h = Harness::work(false);
    let existing = h.work_bg("mail.work", Some(TabPin::TILE));
    let key = h.s().tabs[&existing].pin_key().to_owned();
    h.park_tabs(&[tile(&key, "mail.work"), tile("other-pin", "cal.work")]);
    h.adopt();
    let mut tiles = h.pinned_hosts(&h.work, Some(TabPin::TILE));
    tiles.sort();
    assert_eq!(tiles, ["cal.work", "mail.work"]);
    h.check();
}

#[test]
fn adopting_into_a_partly_populated_nested_folder_preserves_parent_and_split() {
    let mut h = Harness::work(false);
    let held = h.work_bg("a.work", None);
    let child_group = h.folder(&[&held], "Child");
    let ck = h.s().groups[&child_group].pin_key().to_owned();
    let mk = h.s().tabs[&held].pin_key().to_owned();
    let tabs = [mem(&mk, "a.work", &ck), mem("partner", "b.work", &ck)];
    let groups = [grp("parent-grp", "Parent"), sub(&ck, "Child", "parent-grp")];
    h.park(&tabs, &groups, &[("vertical", &[&mk, "partner"])]);
    h.adopt();
    let parent_id = h.named("Parent").id.clone();
    assert_eq!(h.named("Child").parent_id.as_ref(), Some(&parent_id));
    assert_eq!(h.named_hosts("Child"), ["a.work", "b.work"]);
    assert_eq!(h.named_hosts("Parent"), ["a.work", "b.work"]);
    let splits = &h.s().splits;
    let split = splits.values().find(|s| s.window_id == h.win).unwrap();
    assert_eq!(h.hosts(&split.tab_ids()), ["a.work", "b.work"]);
    h.check();
}

#[test]
fn park_pins_merges_with_existing_parked_pins_instead_of_clobbering_them() {
    let mut h = Harness::work(false);
    h.close_this();
    let win = h.open_work_tile_win("live.work");
    h.park_tabs(&[row("stranded-pin", "stranded.work")]);
    h.close_win(&win);
    let urls = parked_urls(h.s(), &h.work);
    assert!(urls.contains(&"https://live.work/") && urls.contains(&"https://stranded.work/"));
    h.check();
}

#[test]
fn adopt_parked_pins_preserves_folder_order_when_held_member_comes_last() {
    let mut h = Harness::work(true);
    let held = h.htab("b.work");
    let group_id = h.folder(&[&held], "Folder");
    h.tab_keys(&[(&held, "tab-b")]);
    h.group_keys(&[(&group_id, "f1")]);
    h.park_tree(
        &[mem("tab-a", "a.work", "f1"), mem("tab-b", "b.work", "f1")],
        &[grp("f1", "Folder")],
    );
    h.switch_work();
    assert_eq!(h.group_hosts(&group_id), ["a.work", "b.work"]);
    let in_g = &h.s().groups[&group_id].tab_ids;
    let win_tabs: Vec<TabId> =
        h.w.order(&h.win)
            .into_iter()
            .filter(|id| in_g.contains(id))
            .collect();
    assert_eq!(h.hosts(&win_tabs), ["a.work", "b.work"]);
    h.check();
}

#[test]
fn adopt_parked_pins_reparents_folders_without_cycle_and_settles_parent_only_updates() {
    for (nest_b_under_a, park_tabs) in [(true, true), (false, false)] {
        let mut h = Harness::work(true);
        let [tab_a, tab_b] = h.htabs(["a.work", "b.work"]);
        let group_a = h.folder(&[&tab_a], "A");
        let group_b = h.folder(&[&tab_b], "B");
        if nest_b_under_a {
            let (group, parent) = (group_b.clone(), Some(group_a.clone()));
            h.w.act(Action::MoveGroup {
                group,
                before: None,
                pinned: true,
                parent,
            });
            h.tab_keys(&[(&tab_a, "tab-a"), (&tab_b, "tab-b")]);
        }
        h.group_keys(&[(&group_a, "ga"), (&group_b, "gb")]);
        let tabs: &[ParkTab<'_>] = if park_tabs {
            &[mem("tab-b", "b.work", "gb"), mem("tab-a", "a.work", "ga")]
        } else {
            &[]
        };
        h.park_tree(tabs, &[grp("gb", "B"), sub("ga", "A", "gb")]);
        h.switch_work();
        let groups = &h.s().groups;
        assert!(groups.contains_key(&group_a) && groups.contains_key(&group_b));
        assert_eq!(groups[&group_b].parent_id, None);
        assert_eq!(groups[&group_a].parent_id, Some(group_b.clone()));
        assert!(groups[&group_b].tab_ids.contains(&tab_a));
        h.check();
    }
}

#[test]
fn adopt_parked_pins_reuses_held_pin_moved_between_folders_or_to_top_app() {
    let mut h = Harness::work(true);
    let [tab_a, tab_keep] = h.htabs(["a.work", "keep.work"]);
    let live_folder = h.folder(&[&tab_a, &tab_keep], "LiveOnly");
    h.tab_keys(&[(&tab_a, "pin-a"), (&tab_keep, "pin-keep")]);
    h.park_tree(
        &[mem("pin-a", "a.work", "pf"), mem("pin-b", "b.work", "pf")],
        &[grp("pf", "Target")],
    );
    h.switch_work();
    let s = h.s();
    let win_ids = &s.windows[&h.win].tab_ids;
    let matching: Vec<&TabId> = win_ids
        .iter()
        .filter(|id| s.tabs[*id].pin_key() == "pin-a")
        .collect();
    assert_eq!(matching, vec![&tab_a]);
    assert_eq!(h.named_hosts("Target"), ["a.work", "b.work"]);
    assert_eq!(h.group_hosts(&live_folder), ["keep.work"]);
    h.check();

    let mut h = Harness::work(true);
    let [tab_a, tab_keep] = h.htabs(["app.work", "keep.work"]);
    let live_folder = h.folder(&[&tab_a, &tab_keep], "Folder");
    h.tab_keys(&[(&tab_a, "top-app-a")]);
    h.park_tabs(&[tile("top-app-a", "app.work")]);
    h.switch_work();
    assert_eq!(h.s().tabs[&tab_a].pin, Some(TabPin::TILE));
    assert!(!h.s().groups[&live_folder].tab_ids.contains(&tab_a));
    assert_eq!(h.group_hosts(&live_folder), ["keep.work"]);
    h.check();
}

#[test]
fn adopt_parked_pins_moves_reused_tab_out_of_stale_parked_folder_regardless_of_group_order() {
    let mut h = Harness::work(true);
    let [tab_target, tab_a, tab_stale] = h.htabs(["target.work", "a.work", "stale.work"]);
    let target_folder = h.folder(&[&tab_target], "Target");
    let stale_folder = h.folder(&[&tab_a, &tab_stale], "Stale");
    h.tab_keys(&[(&tab_target, "pin-target"), (&tab_a, "pin-a")]);
    h.group_keys(&[(&target_folder, "gt"), (&stale_folder, "gs")]);
    let tabs = [
        mem("pin-a", "a.work", "gt"),
        mem("pin-target", "target.work", "gt"),
    ];
    h.park_tree(&tabs, &[grp("gt", "Target"), grp("gs", "Stale")]);
    h.switch_work();
    assert_eq!(h.group_hosts(&target_folder), ["a.work", "target.work"]);
    assert_eq!(h.group_hosts(&stale_folder), ["stale.work"]);
    h.check();
}

#[test]
fn park_pins_does_not_resurrect_old_split_when_current_window_unsplit_both_panes() {
    let mut h = Harness::work(true);
    let [a, b] = h.htabs(["a.work", "b.work"]);
    h.pin_all(&[&a, &b], TabPin::Row);
    h.tab_keys(&[(&a, "ra"), (&b, "rb")]);
    let tabs = [
        ("ra", "a.work"),
        ("rb", "b.work"),
        ("rc", "c.work"),
        ("rd", "d.work"),
    ]
    .map(|(i, host)| row(i, host));
    h.park(
        &tabs,
        &[],
        &[("horizontal", &["ra", "rb"]), ("horizontal", &["rc", "rd"])],
    );
    h.close_this();
    let splits = h.s().persisted.parked_pins[&h.work]
        .splits
        .as_ref()
        .unwrap();
    assert_eq!(splits.len(), 1);
    let kept: Vec<String> = splits[0]
        .slots
        .iter()
        .flat_map(|s| s.tab_ids().into_iter().map(|id| id.as_str().to_owned()))
        .collect();
    assert_eq!(kept, ["rc", "rd"]);
    h.check();
}

#[test]
fn adopt_parked_pins_handles_missing_group_row_ordering_and_counts() {
    let mut h = Harness::work(false);
    h.park_tabs(&[("row-1", "row.work", Some("row"), Some("missing"))]);
    h.switch_work();
    assert!(h.has_pin(TabPin::Row, "row.work"));
    h.check();

    let mut h = Harness::work(true);
    let [t1, t2] = h.htabs(["t1.work", "t2.work"]);
    h.pin_all(&[&t1, &t2], TabPin::TILE);
    h.park_tabs(&[row("ra", "a.work"), row("rb", "b.work")]);
    h.switch_work();
    assert_eq!(
        h.pinned_hosts(&h.work, Some(TabPin::Row)),
        ["a.work", "b.work"]
    );
    h.check();

    let mut h = Harness::work(false);
    h.park_tabs(&[tile("t1", "one.work"), row("r1", "two.work")]);
    let key = "profile_switch_parked_pins_adopted";
    let f = |(k, v): &(&str, u64)| (*k == key).then_some(*v);
    let count = |o: &Outcome| o.counts.iter().filter_map(f).sum::<u64>();
    assert_eq!(count(&h.switch_work()), 2);
    assert_eq!(count(&h.switch_work()), 0);
    h.check();
}

#[test]
fn adopt_parked_pins_keeps_folder_contiguous_and_ordered_with_cross_lane_split() {
    let mut h = Harness::work(true);
    let [tab_b, tab_a, tab_x] = h.htabs(["b.work", "a.work", "x.work"]);
    let group_id = h.folder(&[&tab_b, &tab_a], "Folder");
    h.pin(&tab_x, TabPin::Row);
    h.tab_keys(&[(&tab_a, "pa"), (&tab_b, "pb")]);
    h.group_keys(&[(&group_id, "f1")]);
    h.insert_split("sp-ax", Orientation::Horizontal, &[&tab_a, &tab_x]);
    let wins = Arc::make_mut(&mut h.w.state.windows);
    let window = Arc::make_mut(wins.get_mut(&h.win).unwrap());
    window.tab_ids.retain(|id| id != &tab_x);
    let after_a = window.tab_ids.iter().position(|id| id == &tab_a).unwrap() + 1;
    window.tab_ids.insert(after_a, tab_x.clone());
    let keep = [&tab_a, &tab_b, &tab_x];
    let strip = |h: &Harness| {
        let xs: Vec<TabId> =
            h.w.order(&h.win)
                .into_iter()
                .filter(|id| keep.contains(&id))
                .collect();
        h.hosts(&xs)
    };
    assert_eq!(strip(&h), ["b.work", "a.work", "x.work"]);
    h.park_tree(
        &[mem("pa", "a.work", "f1"), mem("pb", "b.work", "f1")],
        &[grp("f1", "Folder")],
    );
    h.switch_work();
    assert_eq!(strip(&h), ["x.work", "a.work", "b.work"]);
    assert_eq!(h.group_hosts(&group_id), ["a.work", "b.work"]);
    h.check();
}

#[test]
fn adopt_parked_pins_preserves_folder_and_row_order_across_relaunch_and_positions() {
    let names = [
        "t1", "t2", "r1", "f1-a", "f1-b", "f1-c", "r2", "f2-a", "f2-b", "o1", "i1", "i2", "o2",
        "r3",
    ];
    let expected: Vec<String> = names.iter().map(|s| format!("{s}.example")).collect();
    let groups = [
        ("Folder 1", 3..6),
        ("Folder 2", 7..9),
        ("Outer", 9..13),
        ("Inner", 10..12),
    ];
    for position in ["top", "nextToCurrent", "bottom"] {
        let mut h = Harness::plain();
        let patch = SettingsPatch::new()
            .set("newTabPosition", json!(position))
            .set("restoreSession", json!(false));
        h.patch_settings(patch);
        let d: Vec<TabId> = expected.iter().map(|host| h.htab(host)).collect();
        h.pin_all(&[&d[0], &d[1]], TabPin::TILE);
        h.pin_all(&[&d[2], &d[6], &d[13]], TabPin::Row);
        h.folder(&[&d[3], &d[4], &d[5]], "Folder 1");
        h.folder(&[&d[7], &d[8]], "Folder 2");
        h.folder(&[&d[9], &d[10], &d[11], &d[12]], "Outer");
        let inner = Action::CreateGroup {
            tabs: ids(&[&d[10], &d[11]]),
            name: "Inner".into(),
        };
        h.w.act(inner);
        h.arrange(d);
        for (name, range) in &groups {
            assert_eq!(h.named_hosts(name), expected[range.clone()]);
        }
        let dir = tempfile::tempdir().unwrap();
        let data_dir = DataDir::new(dir.path());
        data_dir
            .write_atomic("session.json", h.s().session_json().as_bytes())
            .unwrap();
        let t = h.w.now + 1000;
        let loaded = load(&data_dir, LoadOptions::default(), t, |d| {
            BrowserState::hydrate(d, t)
        });
        let mut w = World {
            state: loaded.value,
            ids: IdGen::with_launch("relaunch"),
            now: t + 1000,
        };
        let (win, work) = (w.open(), w.default_profile());
        let r = Harness { w, win, work };
        let is_pin = |id: &TabId| r.s().in_pinned_container(id.as_str());
        let actual: Vec<TabId> = r.w.order(&r.win).into_iter().filter(is_pin).collect();
        assert_eq!(r.hosts(&actual), expected, "{position}");
        for (name, range) in &groups {
            assert_eq!(
                r.named_hosts(name),
                expected[range.clone()],
                "{name} {position}"
            );
        }
        r.check();
    }
}

#[test]
fn adopt_parked_pins_preserves_order_when_held_pin_comes_after_parked_pin() {
    let mut h = Harness::work(true);
    h.patch_settings(SettingsPatch::new().set("newTabPosition", json!("top")));
    let [held_tile, held_row] = h.htabs(["t2.work", "r2.work"]);
    h.pin(&held_tile, TabPin::TILE);
    h.pin(&held_row, TabPin::Row);
    h.tab_keys(&[(&held_tile, "t2"), (&held_row, "r2")]);
    h.park_tabs(&[
        tile("t1", "t1.work"),
        tile("t2", "t2.work"),
        row("r1", "r1.work"),
        row("r2", "r2.work"),
    ]);
    h.switch_work();
    assert_eq!(
        h.pinned_hosts(&h.work, None),
        ["t1.work", "t2.work", "r1.work", "r2.work"]
    );
    h.check();
}

#[test]
fn restore_group_and_duplicate_group_preserve_member_order() {
    let mut h = Harness::plain();
    h.patch_settings(SettingsPatch::new().set("newTabPosition", json!("top")));
    let first = ["a.ex", "b.ex", "c.ex"];
    let [a, b, c, d, e] = h.htabs(["a.ex", "b.ex", "c.ex", "d.ex", "e.ex"]);
    let g1 = h.folder(&[&a, &b, &c], "First");
    let g2 = h.folder(&[&d, &e], "Second");
    h.arrange(vec![a, b, c, d, e]);
    assert_eq!(h.group_hosts(&g1), first);
    assert_eq!(h.group_hosts(&g2), ["d.ex", "e.ex"]);

    let copy =
        h.w.act(Action::DuplicateGroup { group: g1.clone() })
            .group
            .unwrap();
    assert_eq!(h.group_hosts(&copy), first);
    h.w.act(Action::CloseGroup { group: copy });
    h.w.act(Action::ReopenClosed {
        window: Some(h.win.clone()),
    });
    let is_reopened = |g: &&Arc<TabGroup>| g.window_id == h.win && g.id != g1 && g.name == "First";
    let reopened = h.s().groups.values().find(is_reopened).cloned().unwrap();
    assert_eq!(h.hosts(&reopened.tab_ids), first);

    let loose_hosts = ["u1.ex", "u2.ex", "u3.ex"];
    let [u1, u2, u3] = h.htabs(loose_hosts);
    let (tabs, name, pinned) = (ids(&[&u1, &u2, &u3]), "Loose".into(), false);
    let ug =
        h.w.act(Action::GroupTabs { tabs, name, pinned })
            .group
            .unwrap();
    h.arrange(vec![u1, u2, u3]);
    assert_eq!(h.group_hosts(&ug), loose_hosts);
    h.w.act(Action::CloseGroup { group: ug });
    let id = h.s().closed.groups.last().unwrap().id.clone();
    let old = h.win.clone();
    h.reopen_win();
    h.close_win(&old);
    h.w.act(Action::RestoreClosed {
        id,
        window: Some(h.win.clone()),
    });
    assert_eq!(h.named_hosts("Loose"), loose_hosts);
    h.check();
}

#[test]
fn adopt_parked_pins_preserves_held_split_order_in_rows_and_nested_folders() {
    let setup = |in_folder: bool| {
        let mut h = Harness::work(true);
        let [a, b] = h.htabs(["a.work", "b.work"]);
        let group = if in_folder {
            Some(h.folder(&[&a, &b], "Child"))
        } else {
            h.pin_all(&[&a, &b], TabPin::Row);
            None
        };
        h.split(&[&a, &b], Orientation::Horizontal);
        h.tab_keys(&[(&a, "pin-a"), (&b, "pin-b")]);
        (h, a, b, group)
    };

    let (mut h, a, b, _) = setup(false);
    h.park_tabs(&[row("pin-b", "b.work"), row("pin-c", "c.work")]);
    h.switch_work();
    assert_eq!(
        h.pinned_hosts(&h.work, Some(TabPin::Row)),
        ["a.work", "b.work", "c.work"]
    );
    assert_eq!(h.s().split_of(a.as_str()).unwrap().tab_ids(), vec![a, b]);
    h.check();

    let (mut h, a, b, group_c) = setup(true);
    let group_c = group_c.unwrap();
    h.group_keys(&[(&group_c, "gc")]);
    h.park_tree(
        &[mem("pin-b", "b.work", "gc")],
        &[grp("gp", "Parent"), sub("gc", "Child", "gp")],
    );
    h.switch_work();
    let parent = h.named("Parent").id.clone();
    assert_eq!(h.s().groups[&group_c].parent_id.as_ref(), Some(&parent));
    assert_eq!(h.group_hosts(&group_c), ["a.work", "b.work"]);
    assert_eq!(h.group_hosts(&parent), ["a.work", "b.work"]);
    assert_eq!(h.s().split_of(a.as_str()).unwrap().tab_ids(), vec![a, b]);
    h.check();
}

#[test]
fn new_tab_after_enforces_profile_and_section_with_cross_section_split() {
    let mut h = Harness::plain();
    let other = h.w.create_profile("Other");
    h.patch_settings(SettingsPatch::new().set("newTabPosition", json!("top")));
    let main = h.work.clone();
    let [row_a, row_b, unpinned_x] = h.htabs(["row-a.ex", "row-b.ex", "unpinned-x.ex"]);
    h.pin_all(&[&row_a, &row_b], TabPin::Row);
    h.insert_split("sp-cross", Orientation::Horizontal, &[&row_a, &unpinned_x]);

    h.open_bg("row-c.ex", &main, Some(TabPin::Row), Some(row_a));
    assert_eq!(
        h.pinned_hosts(&main, Some(TabPin::Row)),
        ["row-a.ex", "row-c.ex", "row-b.ex"]
    );

    let other_anchor = h.open_bg("other.ex", &other, None, None);
    h.open_bg("main-top.ex", &main, None, Some(other_anchor));
    let main_unpinned: Vec<String> = h
        .profile_tabs(&main)
        .filter(|t| !t.url.is_empty() && t.pin.is_none())
        .map(|t| strip_host(&t.url))
        .collect();
    assert_eq!(main_unpinned, ["main-top.ex", "unpinned-x.ex"]);
    h.check();
}
