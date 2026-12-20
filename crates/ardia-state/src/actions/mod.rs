use crate::air_traffic::AirTrafficConfig;
use crate::bookmarks::{BookmarkError, BookmarkTree};
use crate::closed::{
    ClearedTabs, ClosedEntry, ClosedGroup, ClosedTab, ClosedWindow, ClosedWindowFrame,
    ClosedWindowGroup, ClosedWindowTab, ParkedGroup, ParkedPins, ParkedTab, SplitShape,
};
use crate::downloads::Download;
use crate::groups::{self, FolderLook, GroupColor, TabGroup};
use crate::history::History;
use crate::ids::{
    BookmarkId, ContainerId, EntryId, GroupId, IdGen, ProfileId, SplitId, TabId, WindowId,
};
use crate::model::{Frame, Millis, Orientation, PageEngine, PageKind, TabLayout, TabPage, TabPin};
use crate::omnibox::url::resolve_input;
use crate::profiles::{ColorChoice, Profile};
use crate::settings::{AfterClosingTab, NewTabPosition, OnLaunch, SettingsPatch};
use crate::shortcuts::{Shortcut, reset_override, set_override};
use crate::splits::{MAX_SPLIT_PANES, PaneDirection, SplitSide, SplitView, even_slots};
use crate::state::{BrowserState, order_sections, section_rank};
use crate::tabs::{FindState, SecurityState, SitePrompt, Tab, TabSnapshot};
use crate::windows::{BrowserWindow, CommandBarState, PeekCard, Popover, Toast, WindowKind};
use ardia_theme::{IconTheme, ProfileColor, ProfileTheme, RgbaColor};
use indexmap::IndexMap;
use std::collections::{HashMap, HashSet};
use std::ops::BitOr;
use std::sync::Arc;

mod action;
mod bookmarks_edit;
mod changes;
mod closing;
mod container_ops;
mod fast_path;
mod folder_looks;
mod group_moves;
mod group_ops;
mod layout_restore;
mod library;
mod move_tabs;
mod peek;
mod pin_homes;
mod pin_mirror;
mod placement;
mod profile_moves;
mod profile_ops;
mod rearrange;
mod reduce;
mod reopen;
mod settings_ops;
mod shared_ungroup;
mod split_ops;
mod split_origins;
mod sync_mark;
mod tab_mirror;
mod tab_ops;
mod tidy_ops;
mod tile_folders;
mod top_app_mirror;
mod window_ops;
mod window_placement;

use crate::omnibox::url::same_page;
pub use action::{Action, GroupPatch, GroupPlace, NewTab, PageUpdate, ProfileLane, ProfilePatch};
use changes::push_unique;
pub(crate) use changes::settle_cast_popovers;
pub use changes::{ChangeSet, DownloadChange, Topics};
pub use group_moves::can_move_group;
pub use pin_homes::{
    away_from_home, keeps_last_page, left_home, left_pinned_page, reopens_at_pinned_url,
    same_address,
};
use top_app_mirror::WindowRestore;
pub(crate) use window_ops::{HistoryPageLookup, parked_tab_snapshot_with};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ActionError {
    #[error("there is no window {0}")]
    NoWindow(String),
    #[error("there is no tab {0}")]
    NoTab(String),
    #[error("there is no profile {0}")]
    NoProfile(String),
    #[error("there is no group {0}")]
    NoGroup(String),
    #[error("there is no split {0}")]
    NoSplit(String),
    #[error("there is no container {0}")]
    NoContainer(String),
    #[error("{0}")]
    Invalid(&'static str),
    #[error("{at}: {why}")]
    LayoutEntry { at: String, why: &'static str },
    #[error(transparent)]
    Bookmark(#[from] BookmarkError),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    pub changes: ChangeSet,
    pub tab: Option<TabId>,
    pub window: Option<WindowId>,
    pub group: Option<GroupId>,
    pub split: Option<SplitId>,
    pub profile: Option<ProfileId>,
    pub closed_windows: Vec<WindowId>,
    pub replacement_tabs: Vec<TabId>,
    pub bookmark: Option<BookmarkId>,
    pub ended_downloads: Vec<Download>,
    pub counts: Vec<(&'static str, u64)>,
    pub reopened: Option<Reopened>,
    pub reopened_tabs: Vec<(TabId, TabId)>,
    pub layout: Option<crate::saved_layout::RestoredLayout>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reopened {
    Tab(TabId),
    Window(WindowId),
    Group(GroupId),
}

pub struct Tx<'a> {
    pub(crate) s: &'a mut BrowserState,
    pub(crate) now: Millis,
    pub(crate) ids: &'a IdGen,
    pub(crate) out: Outcome,
    sidebar_moves: HashSet<TabId>,
    window_restore: Option<WindowRestore>,
    batch_tail: Option<(TabId, usize)>,
    noted_tabs: HashSet<TabId>,
    noted_tabs_len: usize,
    noted_groups: HashSet<GroupId>,
    noted_groups_len: usize,
}

impl<'a> Tx<'a> {
    fn activate_shown_at_load(&mut self) {
        let last_profile = self.s.last_profile_id.clone();
        let shown: Vec<TabId> = self
            .s
            .focus_order
            .iter()
            .filter_map(|id| self.s.windows.get(id))
            .filter_map(|w| w.active_tab_ids.get(&w.profile_id).cloned())
            .collect();
        for id in shown {
            self.activate(&id);
            if groups::innermost_group_of(&self.s.groups, id.as_str()).is_some() {
                crate::shown_tabs::with_shown_tab(Arc::make_mut(&mut self.s.groups), &id);
            }
        }
        self.s.last_profile_id = last_profile;
    }

    fn show_fresh_tabs_at_load(&mut self) {
        let last_profile = self.s.last_profile_id.clone();
        let windows: Vec<(WindowId, ProfileId)> = self
            .s
            .focus_order
            .iter()
            .filter_map(|id| self.s.windows.get(id))
            .filter(|w| w.kind == WindowKind::Main)
            .map(|w| (w.id.clone(), w.profile_id.clone()))
            .collect();
        for (window, profile) in windows {
            match self.empty_card_in(&window, &profile) {
                Some(card) => self.activate(&card),
                None => {
                    let fresh = NewTab {
                        profile: Some(profile),
                        ..NewTab::default()
                    };
                    if self.new_tab(&window, fresh).is_err() {
                        continue;
                    }
                }
            }
        }
        self.s.last_profile_id = last_profile;
    }

    fn empty_card_in(&self, window: &WindowId, profile: &ProfileId) -> Option<TabId> {
        let w = self.s.windows.get(window)?;
        let empty = |id: &TabId| {
            self.s
                .tabs
                .get(id)
                .is_some_and(|t| t.profile_id == *profile && self.s.is_empty_card_tab(t))
                && self.s.group_of(id.as_str()).is_none()
        };
        w.active_tab_ids
            .get(profile)
            .filter(|id| empty(id))
            .or_else(|| w.tab_ids.iter().find(|id| empty(id)))
            .cloned()
    }

    pub(crate) fn new(s: &'a mut BrowserState, now: Millis, ids: &'a IdGen) -> Self {
        Tx {
            s,
            now,
            ids,
            out: Outcome::default(),
            sidebar_moves: HashSet::new(),
            window_restore: None,
            batch_tail: None,
            noted_tabs: HashSet::new(),
            noted_tabs_len: 0,
            noted_groups: HashSet::new(),
            noted_groups_len: 0,
        }
    }

    fn note_tab(&mut self, id: &TabId, topics: Topics, cosmetic: bool) {
        self.out.changes.note(topics, cosmetic);
        push_unique_tracked(
            &mut self.out.changes.tabs,
            &mut self.noted_tabs,
            &mut self.noted_tabs_len,
            id,
        );
    }

    fn note_window(&mut self, id: &WindowId, topics: Topics) {
        self.note_window_as(id, topics, false);
    }

    fn note_window_as(&mut self, id: &WindowId, topics: Topics, cosmetic: bool) {
        self.out.changes.note(topics, cosmetic);
        push_unique(&mut self.out.changes.windows, id);
    }

    fn tab_mut(&mut self, id: &TabId) -> Option<&mut Tab> {
        self.tab_mut_as(id, Topics::TABS, false)
    }

    fn tab_mut_as(&mut self, id: &TabId, topics: Topics, cosmetic: bool) -> Option<&mut Tab> {
        if !self.s.tabs.contains_key(id) {
            return None;
        }
        self.note_tab(id, topics, cosmetic);
        Arc::make_mut(&mut self.s.tabs)
            .get_mut(id)
            .map(Arc::make_mut)
    }

    fn window_mut(&mut self, id: &WindowId) -> Option<&mut BrowserWindow> {
        self.window_mut_as(id, Topics::WINDOWS)
    }

    fn window_mut_as(&mut self, id: &WindowId, topics: Topics) -> Option<&mut BrowserWindow> {
        self.window_mut_with(id, topics, false)
    }

    fn window_mut_with(
        &mut self,
        id: &WindowId,
        topics: Topics,
        cosmetic: bool,
    ) -> Option<&mut BrowserWindow> {
        if !self.s.windows.contains_key(id) {
            return None;
        }
        self.note_window_as(id, topics, cosmetic);
        Arc::make_mut(&mut self.s.windows)
            .get_mut(id)
            .map(Arc::make_mut)
    }

    fn edit_tab(
        &mut self,
        id: &TabId,
        topics: Topics,
        cosmetic: bool,
        edit: impl FnOnce(&mut Tab),
    ) -> Result<bool, ActionError> {
        let current = self.require_tab(id)?;
        let mut next = (*current).clone();
        edit(&mut next);
        if next == *current {
            return Ok(false);
        }
        self.note_tab(id, topics, cosmetic);
        Arc::make_mut(&mut self.s.tabs).insert(id.clone(), Arc::new(next));
        Ok(true)
    }

    fn edit_window(
        &mut self,
        id: &WindowId,
        topics: Topics,
        edit: impl FnOnce(&mut BrowserWindow),
    ) -> Result<bool, ActionError> {
        let current = self.require_window(id)?;
        let mut next = (*current).clone();
        edit(&mut next);
        if next == *current {
            return Ok(false);
        }
        self.note_window(id, topics);
        Arc::make_mut(&mut self.s.windows).insert(id.clone(), Arc::new(next));
        Ok(true)
    }

    fn group_mut(&mut self, id: &GroupId) -> Option<&mut TabGroup> {
        if !self.s.groups.contains_key(id) {
            return None;
        }
        self.out.changes.note(Topics::GROUPS, false);
        push_unique_tracked(
            &mut self.out.changes.groups,
            &mut self.noted_groups,
            &mut self.noted_groups_len,
            id,
        );
        self.s.lookups.reset_groups();
        Arc::make_mut(&mut self.s.groups)
            .get_mut(id)
            .map(Arc::make_mut)
    }

    fn set_groups(&mut self, groups: groups::Groups) {
        self.out.changes.note(Topics::GROUPS, false);
        self.s.lookups.reset_groups();
        self.s.groups = Arc::new(groups);
    }

    fn splits_mut(&mut self) -> &mut crate::state::SplitMap {
        self.out.changes.note(Topics::SPLITS, false);
        self.s.lookups.reset_splits();
        Arc::make_mut(&mut self.s.splits)
    }

    fn closed_mut(&mut self) -> &mut crate::closed::ClosedLists {
        self.out.changes.note(Topics::CLOSED, false);
        Arc::make_mut(&mut self.s.closed)
    }

    fn require_window(&self, id: &WindowId) -> Result<Arc<BrowserWindow>, ActionError> {
        self.s
            .windows
            .get(id)
            .cloned()
            .ok_or_else(|| ActionError::NoWindow(id.to_string()))
    }

    fn require_tab(&self, id: &TabId) -> Result<Arc<Tab>, ActionError> {
        self.s
            .tabs
            .get(id)
            .cloned()
            .ok_or_else(|| ActionError::NoTab(id.to_string()))
    }

    fn require_listed_tab(&self, id: &TabId) -> Result<Arc<Tab>, ActionError> {
        let tab = self.require_tab(id)?;
        if tab.live.peek {
            return Err(ActionError::Invalid("a peek isn't in the tab list yet"));
        }
        Ok(tab)
    }

    fn is_listed(&self, id: &TabId) -> bool {
        self.s.tabs.get(id).is_some_and(|t| !t.live.peek)
    }

    fn resolve_url(&self, input: &str) -> String {
        resolve_input(input, &self.s.default_search_engine().url)
    }

    fn history_mut(&mut self, profile: &ProfileId) -> &mut History {
        let key = self.s.engine_profile(profile);
        self.out.changes.note(Topics::HISTORY, false);
        Arc::make_mut(Arc::make_mut(&mut self.s.history).entry(key).or_default())
    }

    fn bookmarks_mut(&mut self, profile: &ProfileId) -> &mut BookmarkTree {
        let key = self.s.engine_profile(profile);
        let now = self.now;
        self.out.changes.note(Topics::BOOKMARKS, false);
        Arc::make_mut(
            Arc::make_mut(&mut self.s.bookmarks)
                .entry(key.clone())
                .or_insert_with(|| Arc::new(BookmarkTree::new(&key, now))),
        )
    }

    fn settle_groups(&mut self) {
        if !self.out.changes.topics.intersects(Topics::GROUPS) {
            return;
        }
        let nested = groups::nest_groups(&self.s.groups);
        if nested == *self.s.groups {
            return;
        }
        let windows: HashSet<WindowId> = nested
            .values()
            .chain(self.s.groups.values())
            .map(|g| g.window_id.clone())
            .collect();
        self.s.groups = Arc::new(nested);
        for window in windows {
            self.reorder_window(&window);
        }
    }

    fn note_profiles_left(&mut self, prev: &BrowserState) {
        if Arc::ptr_eq(&self.s.windows, &prev.windows) {
            return;
        }
        let left: Vec<(WindowId, ProfileId, bool)> = self
            .s
            .windows
            .iter()
            .filter_map(|(id, w)| {
                let was = prev.windows.get(id)?;
                (was.profile_id != w.profile_id).then(|| {
                    (
                        id.clone(),
                        was.profile_id.clone(),
                        !w.emptied_profiles.is_empty()
                            && w.emptied_profiles == was.emptied_profiles,
                    )
                })
            })
            .collect();
        let now = self.now;
        for (window, profile, stale) in left {
            if let Some(w) = self.window_mut(&window) {
                w.profiles_left_at.insert(profile, now);
                if stale {
                    w.emptied_profiles.clear();
                }
            }
        }
    }

    fn settle_windows(&mut self) {
        let touched: Vec<WindowId> = self
            .out
            .changes
            .windows
            .iter()
            .filter(|w| self.s.windows.get(*w).is_some_and(|w| w.kind.has_tabs()))
            .cloned()
            .collect();
        for window in touched {
            let w = self.s.windows[&window].clone();
            if w.active_tab().is_some_and(|t| {
                self.s
                    .tabs
                    .get(t)
                    .is_some_and(|t| t.window_id == window && t.profile_id == w.profile_id)
            }) {
                continue;
            }
            let shown = w
                .tab_ids
                .iter()
                .find(|t| {
                    self.s
                        .tabs
                        .get(*t)
                        .is_some_and(|t| t.profile_id == w.profile_id)
                })
                .cloned();
            match shown {
                Some(tab) => self.activate(&tab),
                None if w.tab_ids.is_empty() => {
                    self.close_window(&window, false);
                }
                None => {
                    let _ = self.new_tab(
                        &window,
                        NewTab {
                            profile: Some(w.profile_id.clone()),
                            ..NewTab::default()
                        },
                    );
                }
            }
        }
    }

    fn open_window(
        &mut self,
        kind: WindowKind,
        profile: Option<ProfileId>,
        url: Option<String>,
        frame: Option<Frame>,
    ) -> Result<WindowId, ActionError> {
        self.open_window_with_focus(kind, profile, url, frame, true)
    }

    fn run(&mut self, action: Action) -> Result<(), ActionError> {
        match action {
            Action::OpenWindow {
                kind,
                profile,
                url,
                frame,
            } => self.open_window(kind, profile, url, frame).map(|_| ()),
            Action::OpenBackgroundWindow { kind, profile, url } => self
                .open_window_with_focus(kind, Some(profile), Some(url), None, false)
                .map(|_| ()),
            Action::CloseWindow { window } => {
                self.require_window(&window)?;
                let kept = self.close_window(&window, true);
                if kept > 0 {
                    self.out
                        .counts
                        .push(("window_close_tabs_kept", kept as u64));
                }
                Ok(())
            }
            Action::TearOffTabs { tabs, frame } => self
                .open_torn_off_window(&tabs, frame)
                .and_then(|(window, blank)| self.move_torn_off(&tabs, &window, &blank)),
            Action::OpenLastWindowOrNew => self.open_last_window_or_new().map(|_| ()),
            Action::FocusWindow { window } => self.focus_window(&window),
            Action::SetWindowFrame {
                window,
                frame,
                maximized,
                fitted,
            } => self.set_window_frame(&window, frame, maximized, fitted),
            Action::SetFullScreen {
                window,
                on,
                display,
            } => {
                let now = self.now;
                self.edit_window(&window, Topics::WINDOWS, |w| {
                    w.full_screen = on.then_some(w.full_screen.unwrap_or(now));
                    w.display = if on {
                        display.or(w.display.take())
                    } else {
                        None
                    };
                })
                .map(|_| ())
            }
            Action::ToggleSidebar { window } => {
                let hidden = self.s.auto_hides_tabs(window.as_str());
                self.edit_window(&window, Topics::WINDOWS, |w| {
                    w.auto_hide_tabs = Some(!hidden)
                })
                .map(|_| ())
            }
            Action::SetLastTabKeepsWindow { keeps } => {
                self.s.last_tab_keeps_window = keeps;
                self.out.changes.note(Topics::LIVE, true);
                Ok(())
            }
            Action::SetSidebarPeeking { window, peeking } => self
                .edit_window(&window, Topics::CHROME, |w| {
                    w.chrome.sidebar_peeking = peeking
                })
                .map(|_| ()),
            Action::SetTabLayout {
                window: Some(window),
                layout,
            } => self
                .edit_window(&window, Topics::WINDOWS, |w| w.tab_layout = Some(layout))
                .map(|_| ()),
            Action::SetTabLayout {
                window: None,
                layout,
            } => {
                self.update_settings(&SettingsPatch::new().set("tabLayout", layout), false);
                Ok(())
            }
            Action::Dock { window, op } => self
                .edit_window(&window, Topics::WINDOWS, |w| {
                    w.docks.apply(op);
                })
                .map(|_| ()),
            Action::SwitchProfile { window, profile } => self.switch_profile(&window, &profile),
            Action::PromoteLittleArdia { window } => self.promote_little(&window),
            Action::NewTab { window, tab } => self.new_tab(&window, tab).map(|_| ()),
            Action::ActivateTab { tab } => {
                self.require_tab(&tab)?;
                self.switch_to(&tab);
                Ok(())
            }
            Action::SelectTabAt { window, index } => self.select_at(&window, index),
            Action::CycleTab { window, delta } => self.cycle(&window, delta),
            Action::CloseTabs {
                tabs,
                last_closes_window,
            } => {
                self.close_tabs(&tabs, last_closes_window);
                Ok(())
            }
            Action::CloseSyncedTabs { tabs } => {
                self.close_tabs_recording(&tabs, false, false);
                Ok(())
            }
            Action::CloseTabsClosedElsewhere { tabs } => {
                self.close_tabs_closed_elsewhere(&tabs);
                Ok(())
            }
            Action::ForgetTabs { tabs } => {
                self.close_tabs_recording(&tabs, false, false);
                Ok(())
            }
            Action::CancelFreshTab { tab, previous } => self.cancel_fresh_tab(&tab, &previous),
            Action::ReopenClosed { window } => self.reopen(window.as_ref()),
            Action::RestoreClosed { id, window } => self.restore_entry(&id, window.as_ref()),
            Action::RestoreLayout {
                window,
                layout,
                close_others,
            } => self.restore_layout(&window, &layout, close_others),
            Action::ClearRecentlyClosed { window } => {
                self.clear_recently_closed(window.as_ref());
                Ok(())
            }
            Action::MoveTab { tab, window, index } => self.move_tab(&tab, &window, index),
            Action::MoveTabs {
                tabs,
                window,
                before,
            } => self.move_tabs(&tabs, &window, before.as_ref()),
            Action::SetPin { tab, pin } => self.set_pin(&tab, pin),
            Action::DropPinnedRows { tabs, before } => {
                self.drop_pinned_rows(&tabs, before.as_ref())
            }
            Action::PinTabs { tabs, pin } => self.pin_tabs(&tabs, pin),
            Action::MoveTabsToProfile {
                tabs,
                profile,
                before,
                background,
            } => self.move_tabs_to_profile(&tabs, &profile, before.as_ref(), background),
            Action::DropTabsInProfile {
                tabs,
                profile,
                before,
                lane,
            } => self.drop_tabs_in_profile(&tabs, &profile, before.as_ref(), &lane),
            Action::RenameTab { tab, title } => {
                let title = title
                    .map(|s| crate::tabs::single_line(s.trim()))
                    .filter(|s| !s.is_empty());
                self.edit_tab(&tab, Topics::TABS, false, |t| t.custom_title = title)
                    .map(|_| ())
            }
            Action::SetTileLetters { tab, letters } => self
                .edit_tab(&tab, Topics::TABS, false, |t| t.tile_letters = letters)
                .map(|_| ()),
            Action::SetTabLiveItem {
                tab,
                live_item,
                home,
            } => self
                .edit_tab(&tab, Topics::TABS, false, |t| {
                    t.live_item = live_item;
                    if let Some(home) = home {
                        t.pinned_url = home.filter(|h| !crate::tabs::is_blank_address(h));
                    }
                })
                .map(|_| ()),
            Action::SetTabIcon { tab, icon } => self
                .edit_tab(&tab, Topics::TABS, false, |t| {
                    t.custom_icon = icon.filter(|s| !s.is_empty())
                })
                .map(|_| ()),
            Action::SetMuted { tab, muted } => self
                .edit_tab(&tab, Topics::TABS, false, |t| t.muted = muted)
                .map(|_| ()),
            Action::SetSiteMuted { tab, muted } => self.set_site_muted(&tab, muted),
            Action::SetZoom { tab, zoom } => {
                if !crate::zoom::in_range(zoom) {
                    return Err(ActionError::Invalid("zoom must be between 25% and 500%"));
                }
                self.edit_tab(&tab, Topics::TABS, false, |t| t.zoom = zoom)
                    .map(|_| ())
            }
            Action::SetEngine { tab, engine } => self
                .edit_tab(&tab, Topics::TABS, false, |t| t.engine = engine)
                .map(|_| ()),
            Action::MovePage { tab, engine } => self
                .edit_tab(&tab, Topics::TABS, false, |t| {
                    t.engine = Some(engine);
                    let at = if t.url.is_empty() {
                        t.page.nav.clone()
                    } else {
                        Some(t.url.clone())
                    };
                    t.page.made_by = None;
                    if t.page.has_page()
                        && let Some(at) = at
                    {
                        t.page.request(&at);
                    }
                })
                .map(|_| ()),
            Action::MarkPageMade { tab, engine } => self
                .edit_tab(&tab, Topics::TABS, false, |t| t.page.made_by = engine)
                .map(|_| ()),
            Action::RequestAgain { tab } => self
                .edit_tab(&tab, Topics::LIVE, true, |t| {
                    if t.page.has_page() {
                        t.page.renew();
                    }
                })
                .map(|_| ()),
            Action::Navigate { tab, input } => self.navigate(&tab, &input),
            Action::UpdatePage { tab, update } => self.update_page(&tab, update),
            Action::SetPrompts { tab, prompts } => self
                .edit_tab(&tab, Topics::LIVE, true, |t| t.live.prompts = prompts)
                .map(|_| ()),
            Action::SleepTabs { tabs } => {
                self.sleep_tabs(&tabs);
                Ok(())
            }
            Action::UnloadTopApp { tab } => {
                self.unload_top_app(&tab);
                Ok(())
            }
            Action::PopOutTopApp { tab } => self.pop_out_top_app(&tab),
            Action::ForgetPages { tabs } => {
                self.forget_pages(&tabs);
                Ok(())
            }
            Action::DuplicateTab { tab, background } => {
                self.duplicate(&tab, background).map(|_| ())
            }
            Action::SelectTabs { window, tabs } => {
                let valid: Vec<TabId> = tabs
                    .into_iter()
                    .filter(|t| {
                        self.s
                            .tabs
                            .get(t)
                            .is_some_and(|tab| tab.window_id == window)
                    })
                    .collect();
                let w = self
                    .window_mut_as(&window, Topics::CHROME)
                    .ok_or_else(|| ActionError::NoWindow(window.to_string()))?;
                w.chrome.selection_anchor = valid.first().cloned();
                w.chrome.selection = valid;
                Ok(())
            }
            Action::ReturnToPinnedUrl { tab } => self.return_to_pinned(&tab),
            Action::SetPinnedUrl { tab, url } => self.set_pinned_url(&tab, url),
            Action::ToggleReopenAtPinnedUrl { tab } => self.toggle_reopen_at_pinned_url(&tab),
            Action::ClearUnpinned { window } => self.clear_unpinned(&window).map(|_| ()),
            Action::CloseDuplicateTabs { window } => self.close_duplicate_tabs(&window).map(|_| ()),
            Action::ArrangeTabs {
                window,
                tabs,
                moved,
            } => self.arrange_tabs(&window, &tabs, moved),
            Action::CleanUpTabs { tabs } => {
                self.clean_up_tabs(&tabs);
                Ok(())
            }
            Action::Rearrange { from, to } => self.rearrange(&from, &to),
            Action::UndoClear { window } => self.undo_clear(&window).map(|_| ()),
            Action::RemoveClosedPin { tab } => self.remove_closed_pin(&tab).map(|_| ()),
            Action::TidyTabs { window, profile } => self.tidy_tabs(&window, profile.as_ref()),
            Action::TidyPins { window } => {
                self.tidy_in(&window, None, crate::tidy::TidyScope::Pins)
            }
            Action::UntidyTabs { tidied } => self.untidy_tabs(&tidied),
            Action::CreateGroup { tabs, name } => self.create_group(&tabs, &name).map(|_| ()),
            Action::GroupTabs { tabs, name, pinned } => {
                self.create_group_as(&tabs, &name, pinned).map(|_| ())
            }
            Action::UpdateGroup { group, patch } => self.update_group(group, patch),
            Action::AddToGroup { group, tabs } => self.add_to_group(group, tabs),
            Action::DropIntoGroup { group, tabs } => self.drop_into_group(group, tabs),
            Action::RemoveFromGroups { tabs } => self.remove_from_groups(tabs),
            Action::Ungroup { group } => self.ungroup(group),
            Action::CloseGroup { group } => self.close_group(&group),
            Action::DeleteGroup { group } => self.delete_group(&group),
            Action::DuplicateGroup { group } => self.duplicate_group(&group).map(|_| ()),
            Action::NewNestedGroup { parent } => self.new_nested_group(&parent).map(|_| ()),
            Action::MoveGroupToWindow { group, window } => {
                self.move_group_to_window(&group, &window)
            }
            Action::MoveGroupToProfile {
                group,
                profile,
                background,
                place,
            } => self.move_group_to_profile(&group, &profile, background, place.as_ref()),
            Action::SplitTabs { tabs, orientation } => {
                self.split_tabs(&tabs, orientation).map(|_| ())
            }
            Action::OpenSplitPane { window, side, url } => {
                self.open_split_pane(&window, side, url).map(|_| ())
            }
            Action::RemoveFromSplit { tab } => self.remove_from_split(tab),
            Action::Unsplit { split } => self.unsplit(split),
            Action::SwapPanes { a, b } => self.swap_panes(a, b),
            Action::ResizeSplit { split, sizes } => self.resize_split(split, sizes),
            Action::RestackSplit { split, stack_sizes } => self.restack_split(split, stack_sizes),
            Action::FlipSplit { split } => self.flip_split(split),
            Action::ReverseSplit { split } => self.reverse_split(split),
            Action::FocusPane { window, delta } => self.focus_pane(&window, delta),
            Action::MovePane { tab, direction } => self.move_pane(&tab, direction),
            Action::MoveGroup {
                group,
                before,
                pinned,
                parent,
            } => self.move_group(&group, before.as_ref(), pinned, parent.as_ref()),
            Action::AddToTileFolder { tabs, onto, before } => {
                self.add_to_tile_folder(&tabs, &onto, before.as_ref())
            }
            Action::LeaveTileFolder { tabs } => self.leave_tile_folder(&tabs),
            Action::RenameTileFolder {
                window,
                folder,
                name,
            } => self.rename_tile_folder(&window, &folder, &name),
            Action::DropIntoSplit { tab, anchor, side } => {
                self.drop_into_split(&tab, &anchor, side)
            }
            Action::SplitLinkTab { tab, page } => self.split_link_tab(&tab, &page),
            Action::ReplaceSplitPane { pane, tab } => self.replace_split_pane(&pane, &tab),
            Action::PutTabInPane { pane, tab } => self.put_tab_in_pane(&pane, &tab),
            Action::RemoveEmptySplitPane { tab } => self.remove_empty_split_pane(&tab),
            Action::CreateProfile { name, color, icon } => {
                self.create_profile(&name, color, icon, None).map(|_| ())
            }
            Action::CreateProfileAs {
                id,
                name,
                color,
                icon,
            } => self
                .create_profile(&name, color, icon, Some(&id))
                .map(|_| ()),
            Action::RememberFolderLooks { looks } => {
                self.remember_folder_looks(looks);
                Ok(())
            }
            Action::ForgetFolderLooks { engine, folders } => {
                self.forget_folder_looks(&engine, &folders);
                Ok(())
            }
            Action::SetSyncMark { mark } => {
                self.set_sync_mark(mark);
                Ok(())
            }
            Action::ForgetSyncRetired { profiles } => {
                self.forget_sync_retired(&profiles);
                Ok(())
            }
            Action::UpdateProfile { profile, patch } => self.update_profile(&profile, patch),
            Action::ShareProfileData { profile, with } => self.share_profile_data(&profile, &with),
            Action::DeleteProfile { profile } => self.delete_profile(&profile),
            Action::CreateContainer {
                profile,
                name,
                color,
                icon,
            } => self.create_container(&profile, &name, color, icon),
            Action::UpdateContainer {
                profile,
                container,
                name,
                color,
                icon,
            } => self.update_container(&profile, &container, &name, color, icon),
            Action::DeleteContainer { profile, container } => {
                self.delete_container(&profile, &container)
            }
            Action::OpenInContainer {
                profile,
                container,
                window,
                url,
                new_window,
            } => self.open_in_container(&profile, container, window, url, new_window),
            Action::MoveTabToContainer { tab, container } => {
                self.move_tab_to_container(&tab, container)
            }
            Action::ReorderProfiles { order } => self.reorder_profiles(order),
            Action::UpdateSettings { patch, from_sync } => {
                self.update_settings(&patch, from_sync);
                Ok(())
            }
            Action::ApplySyncedSettings {
                patch,
                choice_revisions,
            } => self.apply_synced_settings(&patch, &choice_revisions),
            Action::InferSettings { patch } => {
                self.write_settings(&patch, false, true);
                Ok(())
            }
            Action::SetShortcut { id, shortcut } => self.set_shortcut(id, shortcut),
            Action::ResetShortcut { id } => self.reset_shortcut(id),
            Action::SetFind { tab, find } => self
                .edit_tab(&tab, Topics::LIVE, true, |t| t.live.find = find)
                .map(|_| ()),
            Action::SetPopover { window, popover } => self
                .edit_window(&window, Topics::CHROME, |w| {
                    if popover.is_some() && w.chrome.popover != popover {
                        w.chrome.popover_generation = w.chrome.popover_generation.wrapping_add(1);
                    }
                    w.chrome.popover = popover;
                })
                .map(|_| ()),
            Action::SetCommandBar { window, state } => self
                .edit_window(&window, Topics::CHROME, |w| w.chrome.command_bar = state)
                .map(|_| ()),
            Action::OpenPeek {
                window,
                url,
                source,
            } => self.open_peek(&window, &url, source).map(|_| ()),
            Action::OpenPeekAt {
                window,
                url,
                source,
                click_px,
            } => self
                .open_peek_at(&window, &url, source, click_px)
                .map(|_| ()),
            Action::ClosePeek { window } => self.close_peek(&window),
            Action::PromotePeek { window } => self.promote_peek(&window, false).map(|_| ()),
            Action::PromotePeekBehind { window } => self.promote_peek(&window, true).map(|_| ()),
            Action::PushToast { window, toast } => self.push_toast(window, toast),
            Action::DismissToast { window, id } => self.dismiss_toast(window, id),
            Action::UpsertDownload { download } => self.upsert_download(download),
            Action::RemoveDownload { id } => self.remove_download(id),
            Action::ClearDownloads { window } => self.clear_downloads(window),
            Action::RecordVisit {
                profile,
                url,
                title,
                favicon,
            } => self.record_visit(profile, url, title, favicon),
            Action::UpdateVisit {
                profile,
                url,
                title,
                favicon,
            } => self.update_visit(profile, url, title, favicon),
            Action::RemoveHistory { profile, url } => self.remove_history(profile, url),
            Action::RemoveHistoryPages { profile, urls } => {
                self.remove_history_pages(profile, urls)
            }
            Action::ClearHistory {
                profile,
                since,
                until,
            } => self.clear_history(profile, since, until),
            Action::RecordTypedRedirect {
                profile,
                url,
                target_url,
                title,
                favicon,
                counts_visit,
            } => self.record_typed_redirect(
                &profile,
                crate::omnibox::typed_redirects::RedirectVisit {
                    url: &url,
                    target_url: &target_url,
                    title: &title,
                    favicon: favicon.as_deref(),
                    at: self.now,
                    counts_visit,
                },
            ),
            Action::ReplaceHistory { profile, entries } => self.replace_history(profile, entries),
            Action::AddBookmark {
                profile,
                parent,
                title,
                url,
            } => self.add_bookmark(profile, parent, title, url),
            Action::RemoveBookmark { profile, id } => self.remove_bookmark(profile, id),
            Action::MoveBookmark {
                profile,
                id,
                parent,
                index,
            } => self.move_bookmark(profile, id, parent, index),
            Action::SetAirTraffic { config } => self.set_air_traffic(config),
            Action::RenameBookmark { profile, id, title } => {
                self.rename_bookmark(profile, id, title)
            }
            Action::UpdateBookmark {
                profile,
                id,
                title,
                url,
            } => self.update_bookmark(profile, id, title, url),
            Action::AddBookmarkFolder {
                profile,
                parent,
                title,
                index,
            } => self.add_bookmark_folder(profile, parent, title, index),
            Action::AddBookmarkAt {
                profile,
                parent,
                index,
                title,
                url,
            } => self.add_bookmark_at(profile, parent, index, title, url),
            Action::MoveBookmarks {
                profile,
                ids,
                parent,
                index,
            } => self.move_bookmarks(profile, ids, parent, index),
            Action::RemoveBookmarks { profile, ids } => self.remove_bookmarks(profile, ids),
            Action::RestoreBookmarks { profile, removed } => {
                self.restore_bookmarks(profile, removed)
            }
        }
    }
}

impl BrowserState {
    pub(crate) fn placed_at_load(mut self, now: Millis) -> BrowserState {
        let ids = IdGen::with_launch(format!("{}p", crate::ids::to_base36(now.max(0) as u64)));
        let windows: Vec<WindowId> = self.windows.keys().cloned().collect();
        let mut tx = Tx::new(&mut self, now, &ids);
        for window in &windows {
            tx.reorder_window(window);
        }
        self
    }

    pub(crate) fn settled_at_load(mut self, now: Millis) -> BrowserState {
        let empty = BrowserState::default();
        let ids = IdGen::with_launch(format!("{}s", crate::ids::to_base36(now.max(0) as u64)));
        let active_windows: Vec<(WindowId, ProfileId)> = self
            .window_order
            .iter()
            .filter_map(|id| self.windows.get(id))
            .filter(|w| w.kind == WindowKind::Main)
            .map(|w| (w.id.clone(), w.profile_id.clone()))
            .collect();
        let mut tx = Tx::new(&mut self, now, &ids);
        for (window, profile) in &active_windows {
            if tx.s.persisted.parked_pins.contains_key(profile) {
                tx.adopt_parked_pins(window, profile);
            }
        }
        tx.window_restore = Some(WindowRestore::Session);
        tx.settle_pins(&empty, &HashSet::new());
        match tx.s.settings.on_launch() {
            OnLaunch::KeepTabsUnloaded => tx.show_fresh_tabs_at_load(),
            OnLaunch::KeepWindowsAndTabs | OnLaunch::StartFresh => tx.activate_shown_at_load(),
        }
        self.refresh_frozen_count();
        self
    }

    fn tear_off(
        &self,
        tabs: &[TabId],
        frame: Option<Frame>,
        now: Millis,
        ids: &IdGen,
    ) -> Result<(BrowserState, Outcome), ActionError> {
        let mut seen = HashSet::new();
        let tabs: Vec<TabId> = tabs.iter().filter(|t| seen.insert(*t)).cloned().collect();
        let mut next = self.clone();
        let mut tx = Tx::new(&mut next, now, ids);
        let (window, blank) = tx.open_torn_off_window(&tabs, frame)?;
        let out = std::mem::take(&mut tx.out);
        let (opened, out) = next.settled_with(self, now, ids, Some(out), &HashSet::new(), None);
        let mut next = opened.clone();
        let mut tx = Tx::new(&mut next, now, ids);
        tx.out = out;
        tx.move_torn_off(&tabs, &window, &blank)?;
        let out = std::mem::take(&mut tx.out);
        Ok(next.settled_with(&opened, now, ids, Some(out), &HashSet::new(), None))
    }

    pub fn settled_after(self, prev: &BrowserState, now: Millis, ids: &IdGen) -> BrowserState {
        self.settled_with(prev, now, ids, None, &HashSet::new(), None)
            .0
    }

    fn settled_with(
        mut self,
        prev: &BrowserState,
        now: Millis,
        ids: &IdGen,
        before: Option<Outcome>,
        moved: &HashSet<TabId>,
        restore: Option<WindowRestore>,
    ) -> (BrowserState, Outcome) {
        let mut tx = Tx::new(&mut self, now, ids);
        let tracked = before.is_some();
        tx.out = before.unwrap_or_default();
        tx.settle_groups();
        tx.settle_windows();
        tx.window_restore = restore;
        tx.settle_pins(prev, moved);
        tx.pages_into_splits(prev);
        tx.mirror_tabs(prev);
        tx.unshare_tabs(prev);
        tx.pinned_tabs_leave_live(prev);
        tx.expand_pins_on_pin(prev);
        tx.settle_containers(prev);
        tx.note_profiles_left(prev);
        let out = std::mem::take(&mut tx.out);
        if tracked {
            self.update_frozen_count(prev, &out.changes.tabs);
        } else {
            self.refresh_frozen_count();
        }
        let out = self.finish_settling(prev, now, out, false);
        (self, out)
    }

    fn finish_settling(
        &mut self,
        prev: &BrowserState,
        now: Millis,
        mut out: Outcome,
        plain: bool,
    ) -> Outcome {
        let next = self;
        if crate::auto_clean_up::settle_changes(next, prev, now) {
            out.changes.note(Topics::CLOSED, false);
        }
        if let Some(groups) = crate::shown_tabs::settle_shown_tabs(next, prev) {
            next.groups = Arc::new(groups);
            out.changes.note(Topics::GROUPS, false);
        }
        if !plain && let Some(settled) = crate::pin_share::settle_shared_pins(next, prev) {
            out.changes.note_settled(next, &settled);
            *next = settled;
        }
        if let Some(settled) = peek::settle_stranded_peeks(next) {
            out.changes.note_settled(next, &settled);
            *next = settled;
        }
        for window in &out.changes.windows {
            if changes::settle_selection(next, window) {
                out.changes.topics = out.changes.topics | Topics::CHROME;
            }
        }
        if changes::settle_cast_popovers(
            prev,
            next,
            out.changes.windows.iter(),
            &mut out.changes.closed_cast_dialogs,
        ) {
            out.changes.note(Topics::CHROME, false);
        }
        crate::closed::fingerprint_fresh_clears(next, prev);
        if crate::pin_tables::settle_pin_tables(next, prev) {
            out.changes.note(Topics::PINS, false);
        }
        out.counts.extend(shown_change_counts(next, prev));
        if !Arc::ptr_eq(&next.splits, &prev.splits) {
            next.lookups.reset_splits();
        }
        if !Arc::ptr_eq(&next.groups, &prev.groups) {
            next.lookups.reset_groups();
        }
        debug_assert_eq!(next.frozen_count, next.actual_frozen_count());
        out
    }
}

fn peeks_shown_again(next: &BrowserState, prev: &BrowserState) -> u64 {
    if Arc::ptr_eq(&next.windows, &prev.windows) {
        return 0;
    }
    next.windows
        .keys()
        .filter(|id| {
            let Some(peek) = next.shown_peek(id.as_str()) else {
                return false;
            };
            let held = prev
                .windows
                .get(*id)
                .and_then(|w| w.chrome.peek.as_ref())
                .is_some_and(|was| was.tab_id == peek.tab_id);
            held && prev.shown_peek(id.as_str()).map(|p| &p.tab_id) != Some(&peek.tab_id)
        })
        .count() as u64
}

fn shown_change_counts(next: &BrowserState, prev: &BrowserState) -> Vec<(&'static str, u64)> {
    let kept = if Arc::ptr_eq(&next.groups, &prev.groups) {
        0
    } else {
        crate::shown_tabs::kept_tabs_added(&next.groups, &prev.groups)
    };
    [
        ("group_tabs_kept", kept),
        ("peeks_shown_again", peeks_shown_again(next, prev)),
    ]
    .into_iter()
    .filter(|(_, by)| *by > 0)
    .collect()
}

fn push_unique_tracked<T: Eq + std::hash::Hash + Clone>(
    list: &mut Vec<T>,
    seen: &mut HashSet<T>,
    seen_len: &mut usize,
    id: &T,
) {
    if list.len() < 16 && seen.is_empty() {
        push_unique(list, id);
        return;
    }
    if *seen_len != list.len() {
        if *seen_len < list.len() && !seen.is_empty() {
            seen.extend(list[*seen_len..].iter().cloned());
        } else {
            *seen = list.iter().cloned().collect();
        }
        *seen_len = list.len();
    }
    if seen.insert(id.clone()) {
        list.push(id.clone());
        *seen_len = list.len();
    }
}
