use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Topics(u32);

impl Topics {
    pub const NONE: Topics = Topics(0);
    pub const PROFILES: Topics = Topics(1);
    pub const WINDOWS: Topics = Topics(1 << 1);
    pub const TABS: Topics = Topics(1 << 2);
    pub const GROUPS: Topics = Topics(1 << 3);
    pub const SPLITS: Topics = Topics(1 << 4);
    pub const CLOSED: Topics = Topics(1 << 5);
    pub const SETTINGS: Topics = Topics(1 << 6);
    pub const FOCUS: Topics = Topics(1 << 7);
    pub const PINS: Topics = Topics(1 << 8);
    pub const DOWNLOADS: Topics = Topics(1 << 9);
    pub const HISTORY: Topics = Topics(1 << 10);
    pub const BOOKMARKS: Topics = Topics(1 << 11);
    pub const AIR_TRAFFIC: Topics = Topics(1 << 12);
    pub const LIVE: Topics = Topics(1 << 13);
    pub const CHROME: Topics = Topics(1 << 14);
    pub const BOOKKEEPING: Topics = Topics(1 << 15);
    pub const TYPED_REDIRECTS: Topics = Topics(1 << 16);
    pub const SESSION: Topics = Topics(0x1FF | (1 << 15));
    pub const ALL: Topics = Topics(0x1FFFF);

    pub const fn contains(self, other: Topics) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn intersects(self, other: Topics) -> bool {
        self.0 & other.0 != 0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl BitOr for Topics {
    type Output = Topics;

    fn bitor(self, rhs: Topics) -> Topics {
        Topics(self.0 | rhs.0)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DownloadChange {
    #[default]
    Rows,
    ProgressOnly,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChangeSet {
    pub topics: Topics,
    pub tabs: Vec<TabId>,
    pub windows: Vec<WindowId>,
    pub profiles: Vec<ProfileId>,
    pub history_deleted_profiles: Vec<ProfileId>,
    pub groups: Vec<GroupId>,
    pub closed_cast_dialogs: Vec<i32>,
    pub splits: Vec<SplitId>,
    pub cosmetic_only: bool,
    pub in_memory: bool,
    pub page_details_only: bool,
    pub progress_only: bool,
    pub download_change: DownloadChange,
}

impl Default for ChangeSet {
    fn default() -> Self {
        ChangeSet {
            topics: Topics::NONE,
            tabs: Vec::new(),
            windows: Vec::new(),
            profiles: Vec::new(),
            history_deleted_profiles: Vec::new(),
            groups: Vec::new(),
            closed_cast_dialogs: Vec::new(),
            splits: Vec::new(),
            cosmetic_only: true,
            in_memory: false,
            page_details_only: false,
            progress_only: false,
            download_change: DownloadChange::Rows,
        }
    }
}

pub(crate) fn settle_cast_popovers<'a>(
    before: &BrowserState,
    after: &mut BrowserState,
    windows: impl IntoIterator<Item = &'a WindowId>,
    dismissed: &mut Vec<i32>,
) -> bool {
    let mut changed = false;
    for window in windows {
        let cast = after
            .windows
            .get(window)
            .and_then(|w| match &w.chrome.popover {
                Some(Popover::Cast(tab, id)) => Some((tab, *id)),
                _ => None,
            });
        let shown = cast
            .filter(|(tab, _)| after.tab_is_active_or_peek(window.as_str(), tab))
            .map(|(_, id)| id);
        if let Some(Popover::Cast(_, previous)) = before
            .windows
            .get(window)
            .and_then(|w| w.chrome.popover.as_ref())
            && shown != Some(*previous)
        {
            push_unique(dismissed, previous);
        }
        if let Some((_, id)) = cast
            && shown.is_none()
            && let Some(w) = Arc::make_mut(&mut after.windows).get_mut(window)
        {
            Arc::make_mut(w).chrome.popover = None;
            push_unique(dismissed, &id);
            changed = true;
        }
    }
    changed
}

const SMALL_UNIQUE: usize = 16;

pub(super) fn push_unique<T: PartialEq + Clone>(list: &mut Vec<T>, id: &T) {
    if !list.contains(id) {
        list.push(id.clone());
    }
}

pub(super) fn extend_unique<'a, T: Eq + std::hash::Hash + Clone + 'a>(
    list: &mut Vec<T>,
    items: impl IntoIterator<Item = &'a T>,
) {
    let mut seen: Option<HashSet<T>> = None;
    for item in items {
        if let Some(set) = &mut seen {
            if set.insert(item.clone()) {
                list.push(item.clone());
            }
        } else if list.len() >= SMALL_UNIQUE {
            let mut set: HashSet<T> = list.iter().cloned().collect();
            if set.insert(item.clone()) {
                list.push(item.clone());
            }
            seen = Some(set);
        } else if !list.contains(item) {
            list.push(item.clone());
        }
    }
}

impl ChangeSet {
    pub(super) fn note(&mut self, topics: Topics, cosmetic: bool) {
        self.topics = self.topics | topics;
        if topics.intersects(Topics::SESSION) && !cosmetic {
            self.cosmetic_only = false;
        }
        if topics.intersects(Topics::DOWNLOADS) {
            self.download_change = DownloadChange::Rows;
        }
    }

    pub(super) fn note_download_progress(&mut self) {
        if !self.topics.intersects(Topics::DOWNLOADS) {
            self.download_change = DownloadChange::ProgressOnly;
        }
        self.topics = self.topics | Topics::DOWNLOADS;
    }

    pub fn persists_downloads(&self) -> bool {
        self.topics.intersects(Topics::DOWNLOADS) && self.download_change == DownloadChange::Rows
    }

    pub fn is_empty(&self) -> bool {
        self.topics.is_empty() && !self.in_memory
    }

    pub(crate) fn note_settled(
        &mut self,
        before: &crate::state::BrowserState,
        after: &crate::state::BrowserState,
    ) {
        let mut any_tab = false;
        extend_unique(
            &mut self.tabs,
            after.tabs.iter().filter_map(|(id, tab)| {
                let changed = before
                    .tabs
                    .get(id)
                    .is_none_or(|was| !std::sync::Arc::ptr_eq(was, tab));
                if changed {
                    any_tab = true;
                    Some(id)
                } else {
                    None
                }
            }),
        );
        if any_tab {
            self.note(Topics::TABS, false);
        }
        let mut any_window = false;
        extend_unique(
            &mut self.windows,
            after.windows.iter().filter_map(|(id, window)| {
                let changed = before
                    .windows
                    .get(id)
                    .is_none_or(|was| !std::sync::Arc::ptr_eq(was, window));
                if changed {
                    any_window = true;
                    Some(id)
                } else {
                    None
                }
            }),
        );
        if any_window {
            self.note(Topics::WINDOWS, false);
        }
        if !std::sync::Arc::ptr_eq(&before.groups, &after.groups) {
            self.note(Topics::GROUPS, false);
        }
        if !std::sync::Arc::ptr_eq(&before.persisted, &after.persisted)
            && before.persisted.parked_pins != after.persisted.parked_pins
        {
            self.note(Topics::PINS, false);
        }
    }

    pub fn touches_tab(&self, id: &str) -> bool {
        self.tabs.iter().any(|t| t == id)
    }

    pub fn touches_window(&self, id: &str) -> bool {
        self.windows.iter().any(|w| w == id)
    }

    pub fn persists_session(&self) -> bool {
        self.topics.intersects(Topics::SESSION)
    }

    pub fn merge(&mut self, other: &ChangeSet) {
        let first = self.is_empty();
        self.page_details_only = other.page_details_only && (first || self.page_details_only);
        self.progress_only = other.progress_only && (first || self.progress_only);
        let persists_downloads = self.persists_downloads() || other.persists_downloads();
        self.topics = self.topics | other.topics;
        self.download_change = if self.topics.intersects(Topics::DOWNLOADS) && !persists_downloads {
            DownloadChange::ProgressOnly
        } else {
            DownloadChange::Rows
        };
        self.cosmetic_only &= other.cosmetic_only;
        self.in_memory |= other.in_memory;
        extend_unique(&mut self.tabs, &other.tabs);
        extend_unique(&mut self.windows, &other.windows);
        extend_unique(&mut self.profiles, &other.profiles);
        extend_unique(&mut self.groups, &other.groups);
        extend_unique(&mut self.splits, &other.splits);
    }
}

pub(super) fn settle_selection(state: &mut BrowserState, window: &WindowId) -> bool {
    let Some(w) = state.windows.get(window) else {
        return false;
    };
    if w.chrome.selection.is_empty() && w.chrome.selection_anchor.is_none() {
        return false;
    }
    let profile = w.profile_id.clone();
    let keep = |id: &TabId| {
        state.tabs.get(id).is_some_and(|tab| {
            tab.window_id == *window && tab.profile_id == profile && !tab.live.peek
        })
    };
    if w.chrome.selection_anchor.as_ref() == w.chrome.selection.first()
        && w.chrome.selection.iter().all(keep)
    {
        return false;
    }
    let Some(w) = Arc::make_mut(&mut state.windows).get_mut(window) else {
        return false;
    };
    let chrome = &mut Arc::make_mut(w).chrome;
    retain_selection(&mut chrome.selection, &mut chrome.selection_anchor, keep);
    true
}

fn retain_selection<T: Clone>(
    selection: &mut Vec<T>,
    anchor: &mut Option<T>,
    keep: impl FnMut(&T) -> bool,
) {
    selection.retain(keep);
    *anchor = selection.first().cloned();
}

#[cfg(any(test, kani))]
fn check_selection(mask: u8) {
    let mut rows = vec![0u8, 1, 2];
    let mut anchor = Some(0);
    retain_selection(&mut rows, &mut anchor, |id| mask & (1 << id) != 0);
    assert_eq!(anchor, rows.first().copied());
    assert_eq!(rows.len(), mask.count_ones() as usize);
    for i in 0..3 {
        assert_eq!(rows.contains(&i), mask & (1 << i) != 0);
    }
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(5)]
fn surviving_selection() {
    check_selection(kani::any::<u8>() & 7);
}

#[test]
fn anchor_follows_the_first_survivor() {
    for mask in 0..8 {
        check_selection(mask);
    }
}
