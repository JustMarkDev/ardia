use crate::air_traffic::{AirTrafficConfig, LinkSource, OpenAs, RoutedBy};
use crate::bookmarks::BookmarkTree;
use crate::closed::{ClearedTabs, ClosedEntry, ClosedLists, ParkedPins};
use crate::downloads::DownloadList;
use crate::groups::{self, Groups, TabGroup};
use crate::history::History;
use crate::ids::{GroupId, ProfileId, SplitId, TabId, WindowId};
use crate::json::Fields;
use crate::model::{EffectiveLayout, Millis, PageKind, SidebarSide, TabLayout, TabPin};
use crate::omnibox::engines::{SearchEngine, all_engines, engine_by_id, extension_engine_id};
use crate::omnibox::suggest::SuggestionIndex;
use crate::omnibox::typed_redirects::{TypedRedirect, TypedRedirects};
use crate::persistence::migrations::WRITTEN_SESSION_VERSION;
use crate::persistence::session::SessionData;
use crate::profiles::Profile;
use crate::settings::{AddressBar, Appearance, OnLaunch, Settings, SettingsMeta};
use crate::shortcuts::{Platform, ShortcutMap, default_sources};
use crate::splits::{MAX_SPLIT_PANES, SplitView};
use crate::tabs::Tab;
use crate::windows::{BrowserWindow, WindowKind};
use ardia_theme::{LookSource, PageFrame, Theme};
use indexmap::IndexMap;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

pub type HistoryMap = IndexMap<String, Arc<History>>;
pub type BookmarkMap = IndexMap<String, Arc<BookmarkTree>>;
pub type ProfileMap = IndexMap<ProfileId, Arc<Profile>>;
pub type WindowMap = IndexMap<WindowId, Arc<BrowserWindow>>;
pub type TabMap = IndexMap<TabId, Arc<Tab>>;
pub type SplitMap = IndexMap<SplitId, Arc<SplitView>>;

type SplitLookup = OnceLock<(Arc<SplitMap>, HashMap<String, SplitId>)>;
type GroupLookup = OnceLock<(Arc<Groups>, HashMap<String, GroupId>)>;

#[derive(Clone, Debug, Default)]
pub(crate) struct FastLookups {
    pub(crate) independent_tab_families: bool,
    splits: Arc<SplitLookup>,
    groups: Arc<GroupLookup>,
}

impl FastLookups {
    pub(crate) fn reset_splits(&mut self) {
        self.splits = Arc::new(OnceLock::new());
    }

    pub(crate) fn reset_groups(&mut self) {
        self.groups = Arc::new(OnceLock::new());
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Persisted {
    pub orphaned_profile_data: Vec<String>,
    pub parked_pins: IndexMap<ProfileId, ParkedPins>,
    pub pin_choices: Fields,
    pub pin_sync: Fields,
    pub top_apps_merged: String,
    pub extra: Fields,
    pub row_tables: bool,
}

#[derive(Clone, Debug, Default)]
pub struct BrowserState {
    pub profiles: Arc<ProfileMap>,
    pub profile_order: Arc<Vec<ProfileId>>,
    pub windows: Arc<WindowMap>,
    pub window_order: Arc<Vec<WindowId>>,
    pub focus_order: Arc<Vec<WindowId>>,
    pub tabs: Arc<TabMap>,
    pub(crate) frozen_count: usize,
    pub groups: Arc<Groups>,
    pub splits: Arc<SplitMap>,
    pub closed: Arc<ClosedLists>,
    pub settings: Arc<Settings>,
    pub settings_meta: Arc<SettingsMeta>,
    pub last_profile_id: Option<ProfileId>,
    pub downloads: Arc<DownloadList>,
    pub history: Arc<HistoryMap>,
    pub bookmarks: Arc<BookmarkMap>,
    pub typed_redirects: Arc<TypedRedirects>,
    pub air_traffic: Arc<AirTrafficConfig>,
    pub cleared: Arc<IndexMap<WindowId, ClearedTabs>>,
    pub private_site_mutes: Arc<IndexMap<WindowId, IndexMap<String, bool>>>,
    pub persisted: Arc<Persisted>,
    pub deselected: Arc<crate::auto_clean_up::Deselected>,
    pub last_tab_keeps_window: bool,
    pub(crate) lookups: FastLookups,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkDecision {
    pub profile_id: ProfileId,
    pub open: OpenAs,
    pub group_key: Option<String>,
    pub by: Option<RoutedBy>,
}

mod session;

fn to_json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

pub fn changed_tab_ids(now: &TabMap, was: &TabMap) -> Vec<TabId> {
    if now.len() == was.len() {
        let mut changed = Vec::new();
        let aligned = now
            .iter()
            .zip(was.iter())
            .all(|((id, tab), (was_id, before))| {
                if id != was_id {
                    return false;
                }
                if !Arc::ptr_eq(tab, before) {
                    changed.push(id.clone());
                }
                true
            });
        if aligned {
            return changed;
        }
    }
    let mut changed: Vec<TabId> = now
        .iter()
        .filter(|(id, tab)| was.get(*id).is_none_or(|before| !Arc::ptr_eq(tab, before)))
        .map(|(id, _)| id.clone())
        .collect();
    changed.extend(was.keys().filter(|id| !now.contains_key(*id)).cloned());
    changed
}

pub fn section_rank(tab: &Tab, pinned_members: &HashSet<TabId>) -> u8 {
    match &tab.pin {
        Some(TabPin::Tile { .. }) => 0,
        Some(TabPin::Row) => 1,
        None if pinned_members.contains(&tab.id) => 1,
        None => 2,
    }
}

pub fn order_sections(ids: &[TabId], tabs: &TabMap, groups: &Groups) -> Vec<TabId> {
    let mut out: Vec<TabId> = ids.to_vec();
    sort_sections(&mut out, tabs, &groups::pinned_group_members(groups));
    out
}

fn sort_sections(ids: &mut [TabId], tabs: &TabMap, pinned: &HashSet<TabId>) {
    ids.sort_by_key(|id| tabs.get(id).map_or(2, |t| section_rank(t, pinned)));
}

mod restore_order;
use restore_order::restore_order;

fn sanitized_splits(splits: IndexMap<SplitId, SplitView>, tabs: &TabMap) -> (SplitMap, usize) {
    let panes = |count: usize| count + 1;
    let mut discarded = 0;
    let mut used: HashSet<TabId> = HashSet::new();
    let mut out = SplitMap::default();
    for (id, view) in splits {
        let before = panes(view.pane_count());
        let listed = view.tab_ids();
        let first = listed
            .first()
            .and_then(|t| tabs.get(t))
            .map(|t| t.profile_id.clone());
        let mut once: HashSet<&TabId> = HashSet::new();
        let repeated: HashSet<&TabId> = listed.iter().filter(|t| !once.insert(*t)).collect();
        let gone: HashSet<TabId> = listed
            .iter()
            .filter(|t| {
                !tabs.get(*t).is_some_and(|tab| {
                    tab.window_id == view.window_id && Some(&tab.profile_id) == first.as_ref()
                }) || used.contains(*t)
                    || repeated.contains(t)
            })
            .cloned()
            .collect();
        let fixed = if gone.is_empty() {
            view
        } else {
            view.without_panes(&gone)
        };
        if fixed.pane_count() < 2 || fixed.pane_count() > MAX_SPLIT_PANES {
            discarded += before;
            continue;
        }
        discarded += before - panes(fixed.pane_count());
        used.extend(fixed.tab_ids());
        out.insert(id, Arc::new(fixed.normalized()));
    }
    (out, discarded)
}

impl BrowserState {
    pub fn tab_diff_snapshot(&self) -> Self {
        static EMPTY: std::sync::LazyLock<BrowserState> =
            std::sync::LazyLock::new(BrowserState::default);
        Self {
            windows: self.windows.clone(),
            window_order: self.window_order.clone(),
            focus_order: self.focus_order.clone(),
            tabs: self.tabs.clone(),
            frozen_count: self.frozen_count,
            groups: self.groups.clone(),
            closed: self.closed.clone(),
            ..EMPTY.clone()
        }
    }

    pub fn same_apart_from_library(&self, other: &BrowserState) -> bool {
        self.same_apart_from(other, false)
    }

    pub fn same_apart_from_library_and_tabs(&self, other: &BrowserState) -> bool {
        self.same_apart_from(other, true)
    }

    pub fn tabs_differ_only_in_page_details(&self, other: &BrowserState) -> bool {
        self.tabs.len() == other.tabs.len()
            && other.tabs.iter().all(|(id, next)| {
                self.tabs.get(id).is_some_and(|before| {
                    Arc::ptr_eq(before, next) || before.differs_only_in_page_details(next)
                })
            })
    }

    fn same_apart_from(&self, other: &BrowserState, tabs_may_differ: bool) -> bool {
        let BrowserState {
            profiles,
            profile_order,
            windows,
            window_order,
            focus_order,
            tabs,
            groups,
            splits,
            closed,
            settings,
            settings_meta,
            last_profile_id,
            downloads: _,
            history: _,
            bookmarks,
            typed_redirects: _,
            air_traffic: _,
            cleared,
            private_site_mutes,
            persisted,
            deselected,
            lookups: _,
            frozen_count: _,
            last_tab_keeps_window,
        } = self;
        Arc::ptr_eq(profiles, &other.profiles)
            && Arc::ptr_eq(profile_order, &other.profile_order)
            && Arc::ptr_eq(windows, &other.windows)
            && Arc::ptr_eq(window_order, &other.window_order)
            && Arc::ptr_eq(focus_order, &other.focus_order)
            && (tabs_may_differ || Arc::ptr_eq(tabs, &other.tabs))
            && Arc::ptr_eq(groups, &other.groups)
            && Arc::ptr_eq(splits, &other.splits)
            && Arc::ptr_eq(closed, &other.closed)
            && Arc::ptr_eq(settings, &other.settings)
            && Arc::ptr_eq(settings_meta, &other.settings_meta)
            && *last_profile_id == other.last_profile_id
            && Arc::ptr_eq(bookmarks, &other.bookmarks)
            && Arc::ptr_eq(cleared, &other.cleared)
            && Arc::ptr_eq(private_site_mutes, &other.private_site_mutes)
            && Arc::ptr_eq(persisted, &other.persisted)
            && Arc::ptr_eq(deselected, &other.deselected)
            && *last_tab_keeps_window == other.last_tab_keeps_window
    }

    pub fn from_session(data: SessionData, now: Millis) -> BrowserState {
        Self::hydrate(data, now).0
    }

    pub fn hydrate(data: SessionData, now: Millis) -> (BrowserState, usize) {
        let mut discarded = 0;
        let mut profiles: ProfileMap = data
            .profiles
            .into_iter()
            .map(|(id, p)| (id, Arc::new(p)))
            .collect();
        if profiles.is_empty() {
            let p = Profile::default_profile();
            profiles.insert(p.id.clone(), Arc::new(p));
        }
        let profile_ok = |p: &ProfileId| profiles.contains_key(p);
        let mut tabs: TabMap = TabMap::default();
        for (id, mut tab) in data.tabs {
            if !data.windows.contains_key(&tab.window_id) || !profile_ok(&tab.profile_id) {
                discarded += 1;
                continue;
            }
            if tab.pinned_url.is_none() && tab.pin.is_some() {
                tab.pinned_url = Some(tab.url.clone()).filter(|u| !u.is_empty());
            }
            tabs.insert(id, Arc::new(tab));
        }
        let groups_in: Groups = data
            .groups
            .into_iter()
            .map(|(id, g)| (id, Arc::new(g)))
            .collect();
        let mut windows = WindowMap::default();
        let pinned = groups::pinned_group_members(&groups_in);
        let mut listed_in = vec![None; tabs.len()];
        for (index, (id, mut w)) in data.windows.into_iter().enumerate() {
            let saved_len = w.tab_ids.len();
            w.tab_ids.retain(|t| {
                let Some((slot, _, tab)) = tabs.get_full(t) else {
                    return false;
                };
                if tab.window_id != w.id || listed_in[slot] == Some(index) {
                    return false;
                }
                listed_in[slot] = Some(index);
                true
            });
            discarded += saved_len - w.tab_ids.len();
            sort_sections(&mut w.tab_ids, &tabs, &pinned);
            let Some(first) = w.tab_ids.first() else {
                discarded += 1;
                continue;
            };
            w.active_tab_ids.retain(|p, t| {
                tabs.get_full(&*t).is_some_and(|(slot, _, tab)| {
                    listed_in[slot] == Some(index) && &tab.profile_id == p
                })
            });
            if !profiles.contains_key(&w.profile_id)
                || !w.tab_ids.iter().any(|t| tabs[t].profile_id == w.profile_id)
            {
                w.profile_id = tabs[first].profile_id.clone();
            }
            let profile = w.profile_id.clone();
            if !w.active_tab_ids.contains_key(&profile)
                && let Some(t) = w.tab_ids.iter().find(|t| tabs[*t].profile_id == profile)
            {
                w.active_tab_ids.insert(profile, t.clone());
            }
            w.kind = WindowKind::Main;
            windows.insert(id, Arc::new(w));
        }
        if listed_in.contains(&None) {
            let saved_len = tabs.len();
            let mut slots = listed_in.into_iter();
            tabs.retain(|_, _| slots.next().flatten().is_some());
            discarded += saved_len - tabs.len();
        }
        let window_order = restore_order(data.window_order, &windows, &mut discarded);
        let mut groups = Groups::new();
        for (id, g) in groups_in {
            let tab_ids: Vec<TabId> = g
                .tab_ids
                .iter()
                .filter(|t| {
                    tabs.get(*t).is_some_and(|tab| {
                        tab.window_id == g.window_id
                            && tab.profile_id == g.profile_id
                            && tab.pin.is_none()
                    })
                })
                .cloned()
                .collect();
            discarded += g.tab_ids.len() - tab_ids.len();
            if tab_ids.is_empty() {
                discarded += 1;
                continue;
            }
            let mut g = (*g).clone();
            g.tab_ids = tab_ids;
            groups.insert(id, Arc::new(g));
        }
        let snapshot = groups.clone();
        groups::reparent(&mut groups, &snapshot);
        let nested = groups::nest_groups(&groups);
        for (id, before) in &groups {
            match nested.get(id) {
                Some(after) if Arc::ptr_eq(before, after) => {}
                Some(after) => {
                    let kept: HashSet<_> = after.tab_ids.iter().collect();
                    discarded += before.tab_ids.iter().filter(|t| !kept.contains(*t)).count()
                }
                None => discarded += before.tab_ids.len() + 1,
            }
        }
        let mut groups = nested;
        for w in windows.values() {
            groups::sync_group_order(&mut groups, &w.id, &w.tab_ids);
        }
        let (splits, split_losses) = sanitized_splits(data.splits, &tabs);
        discarded += split_losses;
        let profile_order = restore_order(data.profile_order, &profiles, &mut discarded);
        let mut settings = data.settings;
        if !profiles.contains_key(settings.default_profile_id.as_str()) {
            settings.default_profile_id = profile_order[0].to_string();
        }
        let focused = data
            .focused_window_id
            .filter(|id| windows.contains_key(id))
            .or_else(|| window_order.last().cloned());
        let focus_order: Vec<WindowId> = match &focused {
            Some(f) => std::iter::once(f.clone())
                .chain(window_order.iter().rev().filter(|id| *id != f).cloned())
                .collect(),
            None => Vec::new(),
        };
        let mut closed = data.closed;
        closed.purge_week_old(now);
        closed
            .cleaned_tabs
            .retain(|c| !c.tab.profile_id.is_incognito());
        let keep_profile = |p: &str| profiles.contains_key(p);
        let unknown = data
            .parked_pins
            .keys()
            .filter(|p| !keep_profile(p.as_str()))
            .count()
            + data.pin_choices.keys().filter(|p| !keep_profile(p)).count()
            + data.pin_sync.keys().filter(|p| !keep_profile(p)).count();
        discarded += unknown;
        let persisted = Persisted {
            orphaned_profile_data: data.orphaned_profile_data,
            parked_pins: data
                .parked_pins
                .into_iter()
                .filter(|(p, _)| keep_profile(p.as_str()))
                .collect(),
            pin_choices: data
                .pin_choices
                .into_iter()
                .filter(|(p, _)| keep_profile(p))
                .collect(),
            pin_sync: data
                .pin_sync
                .into_iter()
                .filter(|(p, _)| keep_profile(p))
                .collect(),
            top_apps_merged: data.top_apps_merged,
            extra: data.extra,
            row_tables: data.row_tables,
        };
        let state = BrowserState {
            last_profile_id: data.last_profile_id.filter(|p| profiles.contains_key(p)),
            profiles: Arc::new(profiles),
            profile_order: Arc::new(profile_order),
            windows: Arc::new(windows),
            window_order: Arc::new(window_order),
            focus_order: Arc::new(focus_order),
            tabs: Arc::new(tabs),
            groups: Arc::new(groups),
            splits: Arc::new(splits),
            closed: Arc::new(closed),
            settings: Arc::new(settings),
            settings_meta: Arc::new(data.settings_meta),
            persisted: Arc::new(persisted),
            ..BrowserState::default()
        };
        let state = state.placed_at_load(now);
        let state = match state.settings.on_launch() {
            OnLaunch::KeepWindowsAndTabs | OnLaunch::KeepTabsUnloaded => state,
            OnLaunch::StartFresh => state.closed_for_launch(now),
        };
        (state.settled_at_load(now), discarded)
    }

    fn closed_for_launch(mut self, now: Millis) -> BrowserState {
        let ids = crate::ids::IdGen::with_launch(crate::ids::to_base36(now.max(0) as u64));
        let windows: Vec<WindowId> = self.window_order.iter().cloned().collect();
        let main_windows: Vec<Arc<BrowserWindow>> = windows
            .iter()
            .filter_map(|id| self.windows.get(id))
            .filter(|w| w.kind == WindowKind::Main)
            .cloned()
            .collect();
        let mut tx = crate::actions::Tx::new(&mut self, now, &ids);
        for w in &main_windows {
            tx.park_pins_for_launch(w);
        }
        for w in windows {
            tx.close_window(&w, false);
        }
        Arc::make_mut(&mut self.closed).forget_launch_hints();
        self
    }

    pub fn tab(&self, id: &str) -> Option<&Arc<Tab>> {
        self.tabs.get(id)
    }

    pub fn window(&self, id: &str) -> Option<&Arc<BrowserWindow>> {
        self.windows.get(id)
    }

    pub fn profile(&self, id: &str) -> Option<&Arc<Profile>> {
        self.profiles.get(id)
    }

    pub fn group(&self, id: &str) -> Option<&Arc<TabGroup>> {
        self.groups.get(id)
    }

    pub fn split(&self, id: &str) -> Option<&Arc<SplitView>> {
        self.splits.get(id)
    }

    pub fn is_empty_card_tab(&self, tab: &Tab) -> bool {
        tab.pin.is_none()
            && tab.url.is_empty()
            && !tab.awaits_page_address()
            && !tab.page.has_page()
            && self.split_of(tab.id.as_str()).is_none()
    }

    pub fn new_tab_opens_bar(&self) -> bool {
        self.settings.new_tab_opens() == crate::settings::NewTabOpens::CommandBar
    }

    pub fn hidden_empty_card(&self, tab: &Tab) -> bool {
        self.new_tab_opens_bar() && self.is_empty_card_tab(tab)
    }

    pub fn view_tabs(&self, window: &str, profile: Option<&ProfileId>) -> Vec<&Arc<Tab>> {
        let Some(w) = self.windows.get(window) else {
            return Vec::new();
        };
        let profile = profile.unwrap_or(&w.profile_id);
        w.tab_ids
            .iter()
            .filter_map(|id| self.tabs.get(id))
            .filter(|t| &t.profile_id == profile)
            .collect()
    }

    pub fn active_tab(&self, window: &str) -> Option<&Arc<Tab>> {
        let w = self.windows.get(window)?;
        let id = w.active_tab()?;
        self.tabs.get(id).filter(|t| t.window_id == w.id)
    }

    pub fn shown_peek(&self, window: &str) -> Option<&crate::windows::PeekCard> {
        let w = self.windows.get(window)?;
        let peek = w.chrome.peek.as_ref()?;
        let source_shown = peek
            .source_tab_id
            .as_ref()
            .is_none_or(|s| w.active_tab() == Some(s));
        let own = self
            .tabs
            .get(&peek.tab_id)
            .is_some_and(|t| t.live.peek && t.profile_id == w.profile_id);
        (source_shown && own).then_some(peek)
    }

    pub fn shown_page(&self, window: &str) -> Option<&Arc<Tab>> {
        self.shown_peek(window)
            .and_then(|peek| self.tab(peek.tab_id.as_str()))
            .or_else(|| self.active_tab(window))
    }

    pub fn peek_source_of(&self, tab: &TabId) -> Option<&TabId> {
        let window = self.tabs.get(tab)?.window_id.as_str();
        let peek = self.windows.get(window)?.chrome.peek.as_ref()?;
        (peek.tab_id == *tab).then_some(())?;
        peek.source_tab_id.as_ref()
    }

    pub fn tab_is_active_or_peek(&self, window: &str, tab: &TabId) -> bool {
        self.active_tab(window)
            .is_some_and(|active| active.id == *tab)
            || self
                .shown_peek(window)
                .is_some_and(|peek| peek.tab_id == *tab)
    }

    pub fn fullscreen_tab(&self, window: &str) -> Option<&Arc<Tab>> {
        let full = |id: &str| self.tabs.get(id).filter(|t| t.live.fullscreen);
        if let Some(peek) = self.shown_peek(window)
            && let Some(tab) = full(peek.tab_id.as_str())
        {
            return Some(tab);
        }
        let active = self.windows.get(window)?.active_tab()?;
        if let Some(split) = self.split_of(active.as_str()) {
            for pane in split.tab_ids() {
                if let Some(tab) = full(pane.as_str()) {
                    return Some(tab);
                }
            }
        }
        full(active.as_str())
    }

    pub fn split_of(&self, tab: &str) -> Option<&Arc<SplitView>> {
        if self.splits.is_empty() {
            return None;
        }
        let cached = self.lookups.splits.get_or_init(|| {
            let mut map = HashMap::with_capacity(self.splits.len() * 2);
            for (sid, s) in self.splits.iter() {
                for slot in &s.slots {
                    for t in slot.tab_ids() {
                        map.entry(t.as_str().to_owned())
                            .or_insert_with(|| sid.clone());
                    }
                }
            }
            (Arc::clone(&self.splits), map)
        });
        if Arc::ptr_eq(&cached.0, &self.splits) {
            return cached.1.get(tab).and_then(|sid| self.splits.get(sid));
        }
        self.splits.values().find(|s| s.contains(tab))
    }

    pub fn group_of(&self, tab: &str) -> Option<&Arc<TabGroup>> {
        if self.groups.is_empty() {
            return None;
        }
        let cached = self.lookups.groups.get_or_init(|| {
            let mut depth_map: HashMap<&str, (usize, &GroupId)> =
                HashMap::with_capacity(self.groups.len() * 3);
            for (gid, g) in self.groups.iter() {
                let d = groups::depth(&self.groups, gid.as_str());
                for t in &g.tab_ids {
                    if depth_map
                        .get(t.as_str())
                        .is_none_or(|(prev_d, _)| d >= *prev_d)
                    {
                        depth_map.insert(t.as_str(), (d, gid));
                    }
                }
            }
            let map = depth_map
                .into_iter()
                .map(|(t, (_, gid))| (t.to_owned(), gid.clone()))
                .collect();
            (Arc::clone(&self.groups), map)
        });
        if Arc::ptr_eq(&cached.0, &self.groups) {
            return cached.1.get(tab).and_then(|gid| self.groups.get(gid));
        }
        groups::innermost_group_of(&self.groups, tab).and_then(|g| self.groups.get(&g))
    }

    pub fn sidebar_group_of(&self, tab: &str) -> Option<&TabGroup> {
        let mut current = self.group_of(tab)?.as_ref();
        let mut visible = current;
        for _ in 0..self.groups.len() {
            let Some(parent) = current
                .parent_id
                .as_ref()
                .and_then(|id| self.groups.get(id))
            else {
                break;
            };
            current = parent;
            if parent.collapsed {
                visible = parent;
            }
        }
        Some(visible)
    }

    pub fn fresh_tab_untouched(&self, tab: &str) -> bool {
        let Some(found) = self.tabs.get(tab) else {
            return false;
        };
        self.active_tab(found.window_id.as_str())
            .is_some_and(|active| active.id == found.id)
            && found.url.is_empty()
            && found.pin.is_none()
            && found.live.navigation.is_none()
            && !found.live.loading
            && !found.live.can_go_back
            && !found.live.can_go_forward
            && !found.live.peek
            && self.split_of(tab).is_none()
            && self.group_of(tab).is_none()
    }

    pub fn fresh_tab_returns_to(&self, tab: &str, previous: &str) -> bool {
        let (Some(found), Some(back)) = (self.tabs.get(tab), self.tabs.get(previous)) else {
            return false;
        };
        found.id != back.id
            && back.window_id == found.window_id
            && back.profile_id == found.profile_id
            && !back.live.peek
            && (back.page.has_page() || crate::pin_share::holder_of(self, &back.id).is_none())
            && self.fresh_tab_untouched(tab)
    }

    pub fn cleaned_tabs_for(&self, window: &str) -> &[crate::closed::ClosedTab] {
        let private = self
            .windows
            .get(window)
            .is_some_and(|w| w.kind == crate::windows::WindowKind::Incognito);
        self.closed.cleaned_for(&WindowId::new(window), private)
    }

    pub fn in_pinned_container(&self, tab: &str) -> bool {
        self.tabs
            .get(tab)
            .is_some_and(|t| t.is_pinned() || crate::groups::in_pinned_group(&self.groups, tab))
    }

    pub(crate) fn ignored_on_close(&self, tab: &Tab) -> bool {
        tab.is_unloaded() || self.hidden_empty_card(tab)
    }

    fn closing_closes_window(&self, tab: &TabId) -> bool {
        let Some(listed) = self.tab(tab.as_str()) else {
            return false;
        };
        let Some(w) = self.window(listed.window_id.as_str()) else {
            return false;
        };
        listed.profile_id == w.profile_id
            && !self.in_pinned_container(tab.as_str())
            && self
                .view_tabs(w.id.as_str(), None)
                .iter()
                .all(|t| t.id == *tab || self.ignored_on_close(t))
    }

    pub(crate) fn profile_shown_after_closing(
        &self,
        w: &BrowserWindow,
        closing: impl Fn(&TabId) -> bool,
        regular_pages_only: bool,
    ) -> Option<(ProfileId, TabId)> {
        if w.kind != WindowKind::Main {
            return None;
        }
        let other_profile = |t: &Tab| {
            !closing(&t.id)
                && t.window_id == w.id
                && t.profile_id != w.profile_id
                && !t.profile_id.is_incognito()
                && self.profiles.contains_key(&t.profile_id)
        };
        let holds_open_page = |t: &Tab| {
            other_profile(t)
                && !(regular_pages_only && self.in_pinned_container(t.id.as_str()))
                && !t.url.is_empty()
                && !t.is_unloaded()
                && !self.hidden_empty_card(t)
                && !(t.page.is_asleep() && self.in_pinned_container(t.id.as_str()))
        };
        let landing = |t: &Tab| {
            (
                !matches!(t.page.kind, PageKind::Asleep | PageKind::Frozen { .. }),
                w.active_tab_ids.get(&t.profile_id) == Some(&t.id),
                t.last_active_at,
            )
        };
        let mut best: IndexMap<&ProfileId, &Tab> = IndexMap::new();
        let mut seen_at: IndexMap<&ProfileId, Millis> = IndexMap::new();
        for t in w.tab_ids.iter().filter_map(|id| self.tabs.get(id)) {
            if !holds_open_page(t) {
                continue;
            }
            if !t.unseen && !self.in_pinned_container(t.id.as_str()) {
                let at = seen_at.entry(&t.profile_id).or_insert(t.last_active_at);
                *at = (*at).max(t.last_active_at);
            }
            match best.get(&t.profile_id) {
                Some(b) if landing(b) >= landing(t) => {}
                _ => {
                    best.insert(&t.profile_id, t);
                }
            }
        }
        best.into_iter()
            .max_by_key(|(profile, t)| {
                (
                    w.profiles_left_at.get(*profile),
                    seen_at.get(*profile),
                    t.last_active_at,
                )
            })
            .map(|(profile, t)| (profile.clone(), t.id.clone()))
    }

    pub fn lists_closed_in(
        &self,
        w: &BrowserWindow,
        profile: Option<&ProfileId>,
        closed_in: Option<&WindowId>,
    ) -> bool {
        let default = ProfileId::new(&self.settings.default_profile_id);
        let owner = profile
            .filter(|p| self.profiles.contains_key(*p))
            .unwrap_or(&default);
        w.lists_closed_from(owner, closed_in)
    }

    pub fn lists_closed_group_in(
        &self,
        w: &BrowserWindow,
        group: &crate::closed::ClosedGroup,
    ) -> bool {
        group
            .tabs
            .first()
            .is_some_and(|t| self.lists_closed_in(w, Some(&t.profile_id), Some(&group.window_id)))
    }

    fn pinned_items_remain_without(&self, tab: &TabId) -> bool {
        let Some(w) = self
            .tab(tab.as_str())
            .and_then(|t| self.window(t.window_id.as_str()))
        else {
            return false;
        };
        self.view_tabs(w.id.as_str(), None)
            .iter()
            .any(|t| t.id != *tab && self.in_pinned_container(t.id.as_str()))
            || self
                .groups
                .values()
                .any(|g| g.pinned && g.window_id == w.id && g.profile_id == w.profile_id)
    }

    pub fn leaves_empty_window(&self, tab: &TabId) -> bool {
        let Some(listed) = self.tab(tab.as_str()) else {
            return false;
        };
        let Some(w) = self.window(listed.window_id.as_str()) else {
            return false;
        };
        if w.kind == WindowKind::LittleArdia {
            return false;
        }
        if self.last_tab_keeps_window {
            return self.closing_closes_window(tab);
        }
        let empty_card = self.is_empty_card_tab(listed);
        if !empty_card && self.pinned_items_remain_without(tab) {
            return self.closing_closes_window(tab);
        }
        if !self.new_tab_opens_bar() || empty_card {
            return false;
        }
        self.closing_closes_window(tab)
    }

    pub fn tab_layout(&self, window: &str) -> TabLayout {
        self.windows
            .get(window)
            .and_then(|w| w.tab_layout)
            .unwrap_or(self.settings.tab_layout)
    }

    pub fn minimalism_in(&self, window: &str) -> bool {
        self.settings.minimalism_mode
            && self
                .windows
                .get(window)
                .is_none_or(|w| w.kind != WindowKind::LittleArdia)
    }

    pub fn effective_layout(&self, window: &str) -> EffectiveLayout {
        EffectiveLayout::of(
            self.tab_layout(window),
            self.settings.address_bar == AddressBar::Sidebar || self.minimalism_in(window),
        )
    }

    pub fn page_frame_inset_in(&self, window: &str, full_screen: bool) -> f32 {
        self.page_frame_inset_under_menu_bar(window, full_screen, false)
    }

    pub fn page_frame_inset_under_menu_bar(
        &self,
        window: &str,
        full_screen: bool,
        menu_bar_shown: bool,
    ) -> f32 {
        let mut rules = self
            .settings
            .frame_rules(full_screen, self.auto_hides_tabs(window));
        rules.borderless_mode |= self.minimalism_in(window);
        rules.menu_bar_shown = menu_bar_shown;
        ardia_theme::layout::page_frame_inset(self.settings.page_frame as f32, rules)
    }

    pub fn auto_hides_tabs(&self, window: &str) -> bool {
        self.windows
            .get(window)
            .and_then(|w| w.auto_hide_tabs)
            .unwrap_or(self.settings.auto_hide_tabs)
    }

    pub fn sidebar_shown(&self, window: &str) -> bool {
        self.windows
            .get(window)
            .is_some_and(|w| w.kind.shows_sidebar())
            && !self.auto_hides_tabs(window)
    }

    pub fn sidebar_side(&self, window: &str) -> SidebarSide {
        match self.windows.get(window) {
            Some(w) if w.kind == WindowKind::LittleArdia => SidebarSide::Left,
            _ if self.tab_layout(window) == TabLayout::Sidebar => self.settings.sidebar_side,
            _ => SidebarSide::Left,
        }
    }

    pub fn sidebar_width(&self, window_width: Option<f32>) -> f32 {
        ardia_theme::layout::shown_sidebar_width(self.settings.sidebar_width as f32, window_width)
    }

    pub fn page_frame(&self, window: &str, window_radius: f32) -> PageFrame {
        let full_screen = self.windows.get(window).is_some_and(|w| w.is_full_screen());
        let inset = self.page_frame_inset_in(window, full_screen);
        PageFrame::concentric(inset, window_radius)
    }

    pub fn engine_profile(&self, profile: &ProfileId) -> String {
        if profile.is_incognito() {
            return format!(
                "{}@{}",
                profile.as_str().split('@').next().unwrap_or(""),
                self.engine_profile(&profile.incognito_original())
            );
        }
        self.profiles.get(profile).map_or_else(
            || {
                if profile.as_str() == crate::ids::DEFAULT_PROFILE_ID {
                    String::new()
                } else {
                    profile.to_string()
                }
            },
            |p| p.engine_profile(),
        )
    }

    pub fn last_active_profile(&self) -> ProfileId {
        if let Some(main) = self
            .focus_order
            .iter()
            .filter_map(|id| self.windows.get(id))
            .find(|w| w.kind == WindowKind::Main && self.profiles.contains_key(&w.profile_id))
        {
            return main.profile_id.clone();
        }
        if let Some(last) = self
            .last_profile_id
            .as_ref()
            .filter(|p| self.profiles.contains_key(*p))
        {
            return last.clone();
        }
        for id in self
            .focus_order
            .iter()
            .chain(self.window_order.iter().rev())
        {
            if let Some(w) = self
                .windows
                .get(id)
                .filter(|w| w.kind != WindowKind::LittleArdia)
            {
                let profile = if w.profile_id.is_incognito() {
                    w.profile_id.incognito_original()
                } else {
                    w.profile_id.clone()
                };
                if self.profiles.contains_key(&profile) {
                    return profile;
                }
            }
        }
        let default = ProfileId::new(&self.settings.default_profile_id);
        if self.profiles.contains_key(&default) {
            return default;
        }
        self.profile_order
            .iter()
            .find(|p| self.profiles.contains_key(*p))
            .or_else(|| self.profiles.keys().next())
            .cloned()
            .unwrap_or(default)
    }

    pub fn main_window_for(&self, profile: Option<&ProfileId>) -> Option<&WindowId> {
        let order: Vec<&WindowId> = self
            .focus_order
            .iter()
            .chain(self.window_order.iter())
            .filter(|id| {
                self.windows
                    .get(*id)
                    .is_some_and(|w| w.kind == WindowKind::Main)
            })
            .collect();
        profile
            .and_then(|p| {
                order
                    .iter()
                    .find(|id| &self.windows[**id].profile_id == p)
                    .copied()
            })
            .or_else(|| order.first().copied())
    }

    pub fn app_dark(&self, system_dark: bool) -> bool {
        match self.settings.appearance {
            Appearance::Auto => system_dark,
            Appearance::Light => false,
            Appearance::Dark => true,
        }
    }

    pub fn theme(&self, window: &str, system_dark: bool, system_increase_contrast: bool) -> Theme {
        let Some(w) = self.windows.get(window) else {
            return self.look_theme(
                &self.last_active_profile(),
                false,
                system_dark,
                system_increase_contrast,
                LookSource::Utility,
            );
        };
        let incognito = w.kind == WindowKind::Incognito;
        let profile = if w.profile_id.is_incognito() {
            w.profile_id.incognito_original()
        } else {
            w.profile_id.clone()
        };
        self.profile_theme(&profile, incognito, system_dark, system_increase_contrast)
    }

    pub fn profile_theme(
        &self,
        profile: &ProfileId,
        incognito: bool,
        system_dark: bool,
        system_increase_contrast: bool,
    ) -> Theme {
        let source = if self.settings.spaces_follow_appearance {
            LookSource::App
        } else {
            LookSource::Own
        };
        self.look_theme(
            profile,
            incognito,
            system_dark,
            system_increase_contrast,
            source,
        )
    }

    fn look_theme(
        &self,
        profile: &ProfileId,
        incognito: bool,
        system_dark: bool,
        system_increase_contrast: bool,
        source: LookSource,
    ) -> Theme {
        let app_dark = self.app_dark(system_dark);
        let (color, custom) = self
            .profiles
            .get(profile)
            .map_or((ardia_theme::ProfileColor::Plum, None), |p| {
                (p.color.preset(), p.theme.clone())
            });
        let theme = Theme::scoped(
            incognito,
            color,
            custom.as_ref(),
            app_dark,
            source,
            self.settings.adapt_text_to_color,
        );
        if self.settings.high_contrast_text(system_increase_contrast) {
            theme.high_contrast()
        } else {
            theme
        }
    }

    pub fn history_of(&self, profile: &ProfileId) -> Option<&Arc<History>> {
        self.history.get(&self.engine_profile(profile))
    }

    pub fn bookmarks_of(&self, profile: &ProfileId) -> Option<&Arc<BookmarkTree>> {
        self.bookmarks.get(&self.engine_profile(profile))
    }

    pub fn suggestion_history(&self, profile: &ProfileId) -> Option<&Arc<History>> {
        self.history_of(profile)
            .filter(|_| self.settings.command_bar_history)
    }

    pub fn suggestion_bookmarks(&self, profile: &ProfileId) -> Option<&Arc<BookmarkTree>> {
        self.bookmarks_of(profile)
            .filter(|_| self.settings.show_bookmarks)
    }

    pub fn suggestion_redirects(&self, profile: &ProfileId) -> &[TypedRedirect] {
        if !self.settings.command_bar_history || profile.is_incognito() {
            return &[];
        }
        self.typed_redirects.of(&self.engine_profile(profile))
    }

    pub fn suggestion_index(&self, profile: &ProfileId) -> SuggestionIndex {
        let history = self.suggestion_history(profile);
        let bookmarks = self.suggestion_bookmarks(profile);
        let redirects = self.suggestion_redirects(profile);
        SuggestionIndex::build_with_redirects(
            history.into_iter().flat_map(|h| h.rows()),
            redirects.iter().map(TypedRedirect::row),
            bookmarks.into_iter().flat_map(|b| b.rows()),
        )
    }

    pub fn search_engines(&self) -> Vec<SearchEngine> {
        all_engines(
            &self.settings.custom_search_engines,
            &self.settings.extension_search_engines,
            &self.settings.custom_search_url,
        )
    }

    pub fn default_search_engine(&self) -> SearchEngine {
        let engines = self.search_engines();
        let controlling = self
            .settings
            .extension_search_engines
            .iter()
            .find(|e| e.is_default)
            .map(|e| extension_engine_id(&e.extension_id));
        engine_by_id(
            &engines,
            controlling
                .as_deref()
                .unwrap_or(&self.settings.search_engine),
        )
    }

    pub fn shortcut_map(&self, platform: Platform) -> ShortcutMap {
        ShortcutMap::resolve(
            &default_sources(platform, &self.profile_order),
            &self.settings.shortcuts,
        )
    }

    pub fn shortcut_map_on(
        &self,
        platform: Platform,
        layer: &crate::shortcuts::ShiftLayer,
    ) -> ShortcutMap {
        ShortcutMap::resolve_on(
            &default_sources(platform, &self.profile_order),
            &self.settings.shortcuts,
            layer,
        )
    }

    pub fn route_link(&self, url: &str, source: &LinkSource) -> LinkDecision {
        let usable = |p: &ProfileId, group: Option<&str>| {
            self.profiles.contains_key(p)
                && !p.is_incognito()
                && group.is_none_or(|key| {
                    self.groups
                        .values()
                        .any(|g| &g.profile_id == p && g.pin_key() == key)
                })
        };
        match self.air_traffic.route(url, source, usable) {
            Some(route) => LinkDecision {
                profile_id: route
                    .target
                    .profile_id
                    .unwrap_or_else(|| self.last_active_profile()),
                open: route.target.open,
                group_key: route.target.group_key,
                by: Some(route.by),
            },
            None => LinkDecision {
                profile_id: self.last_active_profile(),
                open: if self.settings.open_links_in_little_ardia {
                    OpenAs::LittleArdia
                } else {
                    OpenAs::Tab
                },
                group_key: None,
                by: None,
            },
        }
    }

    pub fn newest_closed(&self, window: Option<&WindowId>) -> Option<ClosedEntry<'_>> {
        let target = window.and_then(|w| self.windows.get(w));
        let private = target.is_some_and(|w| w.kind == WindowKind::Incognito);
        let listed = |profile: Option<&ProfileId>, closed_in: Option<&WindowId>| {
            target.is_none_or(|w| self.lists_closed_in(w, profile, closed_in))
        };
        self.closed.newest(|entry| match entry {
            ClosedEntry::Tab(c) if c.tab.profile_id.is_incognito() => {
                target.is_some_and(|w| w.id == c.window_id)
            }
            ClosedEntry::Tab(c) => !private && listed(Some(&c.tab.profile_id), Some(&c.window_id)),
            ClosedEntry::Window(c) => !private && listed(c.window.profile_id.as_ref(), None),
            ClosedEntry::Group(c) => {
                !private && target.is_none_or(|w| self.lists_closed_group_in(w, c))
            }
        })
    }

    pub fn saved_windows(&self) -> impl Iterator<Item = &Arc<BrowserWindow>> {
        self.window_order
            .iter()
            .filter_map(|id| self.windows.get(id))
            .filter(|w| w.kind.is_saved())
    }

    pub fn to_session_value(&self) -> Value {
        let saved: HashSet<&WindowId> = self.saved_windows().map(|w| &w.id).collect();
        let public = |p: &ProfileId| !p.is_incognito();
        let rows = |list: Vec<Value>| -> Value {
            if self.persisted.row_tables {
                Value::Object(
                    list.into_iter()
                        .filter_map(|row| Some((row.get("id")?.as_str()?.to_owned(), row)))
                        .collect(),
                )
            } else {
                Value::Array(list)
            }
        };
        let mut out = Map::new();
        out.insert(
            "profiles".into(),
            Value::Object(
                self.profiles
                    .iter()
                    .filter(|(id, _)| public(id))
                    .map(|(id, p)| (id.to_string(), to_json(&**p)))
                    .collect(),
            ),
        );
        out.insert(
            "profileOrder".into(),
            Value::Array(
                self.profile_order
                    .iter()
                    .filter(|p| public(p))
                    .map(|p| Value::from(p.as_str()))
                    .collect(),
            ),
        );
        out.insert(
            "orphanedProfileData".into(),
            self.persisted
                .orphaned_profile_data
                .iter()
                .map(|s| Value::from(s.as_str()))
                .collect(),
        );
        out.insert("settings".into(), self.settings.to_value());
        out.insert("settingsMeta".into(), to_json(&*self.settings_meta));
        out.insert(
            "windows".into(),
            rows(self.saved_windows().map(|w| to_json(&**w)).collect()),
        );
        out.insert(
            "windowOrder".into(),
            Value::Array(
                self.saved_windows()
                    .map(|w| Value::from(w.id.as_str()))
                    .collect(),
            ),
        );
        out.insert(
            "focusedWindowId".into(),
            self.focus_order
                .iter()
                .find(|id| saved.contains(id))
                .map_or(Value::Null, |id| Value::from(id.as_str())),
        );
        out.insert(
            "lastProfileId".into(),
            self.last_profile_id
                .as_ref()
                .map_or(Value::Null, |p| Value::from(p.as_str())),
        );
        out.insert(
            "tabs".into(),
            rows(
                self.tabs
                    .values()
                    .filter(|t| {
                        saved.contains(&t.window_id) && public(&t.profile_id) && !t.live.peek
                    })
                    .map(|t| to_json(&**t))
                    .collect(),
            ),
        );
        out.insert(
            "groups".into(),
            rows(
                self.groups
                    .values()
                    .filter(|g| saved.contains(&g.window_id))
                    .map(|g| to_json(&**g))
                    .collect(),
            ),
        );
        out.insert(
            "splits".into(),
            rows(
                self.splits
                    .values()
                    .filter(|s| saved.contains(&s.window_id))
                    .map(|s| to_json(&**s))
                    .collect(),
            ),
        );
        out.insert(
            "closedTabs".into(),
            Value::Array(
                self.closed
                    .tabs
                    .iter()
                    .filter(|c| public(&c.tab.profile_id))
                    .map(to_json)
                    .collect(),
            ),
        );
        out.insert(
            "closedWindows".into(),
            Value::Array(
                self.closed
                    .windows
                    .iter()
                    .filter(|c| c.tabs.iter().all(|t| public(&t.snapshot.profile_id)))
                    .map(to_json)
                    .collect(),
            ),
        );
        out.insert(
            "parkedPins".into(),
            Value::Object(
                self.persisted
                    .parked_pins
                    .iter()
                    .filter(|(p, _)| public(p))
                    .map(|(p, park)| (p.to_string(), to_json(park)))
                    .collect(),
            ),
        );
        out.insert(
            "pinChoices".into(),
            Value::Object(self.persisted.pin_choices.clone()),
        );
        out.insert(
            "pinSync".into(),
            Value::Object(self.persisted.pin_sync.clone()),
        );
        out.insert(
            "topAppsMerged".into(),
            Value::from(self.persisted.top_apps_merged.as_str()),
        );
        out.insert(
            "closedGroups".into(),
            Value::Array(
                self.closed
                    .groups
                    .iter()
                    .filter(|c| c.tabs.iter().all(|t| public(&t.profile_id)))
                    .map(to_json)
                    .collect(),
            ),
        );
        out.insert(
            "deletedGroups".into(),
            Value::Array(
                self.closed
                    .deleted_groups
                    .iter()
                    .filter(|c| c.tabs.iter().all(|t| public(&t.profile_id)))
                    .map(to_json)
                    .collect(),
            ),
        );
        out.insert(
            "cleanedTabs".into(),
            Value::Array(
                self.closed
                    .cleaned_tabs
                    .iter()
                    .filter(|c| public(&c.tab.profile_id))
                    .map(to_json)
                    .collect(),
            ),
        );
        for (key, value) in &self.persisted.extra {
            out.entry(key.clone()).or_insert_with(|| value.clone());
        }
        out.insert("version".into(), WRITTEN_SESSION_VERSION.into());
        Value::Object(out)
    }

    pub fn profile_index(
        &self,
        window: &WindowId,
        profile: &ProfileId,
        tab: &TabId,
    ) -> Option<usize> {
        let w = self.windows.get(window)?;
        let mut i = 0;
        for id in &w.tab_ids {
            if id == tab {
                return Some(i);
            }
            if self.tabs.get(id).is_some_and(|t| &t.profile_id == profile) {
                i += 1;
            }
        }
        None
    }
}

#[cfg(test)]
mod changed_tab_ids_tests {
    use super::*;

    fn tab(id: &str, url: &str) -> Arc<Tab> {
        Arc::new(Tab::new(
            TabId::new(id),
            WindowId::new("w-1"),
            ProfileId::new("p-1"),
            url,
            0,
        ))
    }

    fn map(tabs: &[&Arc<Tab>]) -> TabMap {
        tabs.iter().map(|t| (t.id.clone(), Arc::clone(t))).collect()
    }

    fn ids(now: &TabMap, was: &TabMap) -> Vec<String> {
        changed_tab_ids(now, was)
            .iter()
            .map(|id| id.as_str().to_owned())
            .collect()
    }

    #[test]
    fn aligned_maps_report_only_replaced_tabs() {
        let (a, b, c) = (
            tab("a", "https://a.test/"),
            tab("b", "https://b.test/"),
            tab("c", "https://c.test/"),
        );
        let edited = tab("b", "https://b.test/next");
        let was = map(&[&a, &b, &c]);
        assert!(ids(&was.clone(), &was).is_empty());
        assert_eq!(ids(&map(&[&a, &edited, &c]), &was), ["b"]);
    }

    #[test]
    fn reordered_keys_report_only_replaced_tabs() {
        let (a, b, c) = (
            tab("a", "https://a.test/"),
            tab("b", "https://b.test/"),
            tab("c", "https://c.test/"),
        );
        let edited = tab("c", "https://c.test/next");
        let was = map(&[&a, &b, &c]);
        assert!(ids(&map(&[&c, &a, &b]), &was).is_empty());
        assert_eq!(ids(&map(&[&edited, &b, &a]), &was), ["c"]);
    }

    #[test]
    fn additions_and_removals_list_new_ids_then_removed_ids() {
        let (a, b, c) = (
            tab("a", "https://a.test/"),
            tab("b", "https://b.test/"),
            tab("c", "https://c.test/"),
        );
        let was = map(&[&a, &b]);
        assert_eq!(ids(&map(&[&a, &b, &c]), &was), ["c"]);
        assert_eq!(ids(&map(&[&a]), &was), ["b"]);
        assert_eq!(ids(&map(&[&c, &a]), &was), ["c", "b"]);
    }

    #[test]
    fn equal_length_replacement_lists_added_and_removed_ids() {
        let (a, b, c) = (
            tab("a", "https://a.test/"),
            tab("b", "https://b.test/"),
            tab("c", "https://c.test/"),
        );
        assert_eq!(ids(&map(&[&a, &c]), &map(&[&a, &b])), ["c", "b"]);
    }

    #[test]
    fn key_mismatch_after_a_changed_entry_discards_the_partial_fast_path() {
        let (a, b, c) = (
            tab("a", "https://a.test/"),
            tab("b", "https://b.test/"),
            tab("c", "https://c.test/"),
        );
        let edited = tab("a", "https://a.test/next");
        let was = map(&[&a, &b, &c]);
        assert_eq!(ids(&map(&[&edited, &c, &b]), &was), ["a"]);
        let gone = map(&[&edited, &b, &tab("d", "https://d.test/")]);
        assert_eq!(ids(&gone, &was), ["a", "d", "c"]);
    }
}
