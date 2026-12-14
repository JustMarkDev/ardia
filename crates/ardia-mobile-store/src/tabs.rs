pub use ardia_browsing_core::archive::{AutoArchiveInterval, is_auto_archive_due};
pub use ardia_browsing_core::url::is_syncable_url;

pub const POSITION_STEP: f64 = 1024.0;
pub const UNDO_LIMIT: usize = 20;
pub const RECENT_TABS_LIMIT: usize = 8;
pub const ARCHIVE_CARD_THRESHOLD: usize = 8;
pub const ARCHIVE_RETENTION_MS: i64 = ardia_browsing_core::history::HISTORY_RETENTION_MS;
pub const ARCHIVE_LIMIT: usize = 2000;
pub const MOST_MOVED_TABS: usize = 2000;
pub const MOST_SPACES: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TabOrigin {
    Typed,
    Search,
    Link,
    Sync,
    Share,
    Sent,
}

impl TabOrigin {
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Typed => "typed",
            Self::Search => "search",
            Self::Link => "link",
            Self::Sync => "sync",
            Self::Share => "share",
            Self::Sent => "sent",
        }
    }

    #[must_use]
    pub fn from_key(key: &str) -> Self {
        match key {
            "search" => Self::Search,
            "link" => Self::Link,
            "sync" => Self::Sync,
            "share" => Self::Share,
            "sent" => Self::Sent,
            _ => Self::Typed,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    pub id: String,
    pub url: String,
    pub title: String,
    pub created_ms: i64,
    pub last_active_ms: i64,
    pub archived_at_ms: Option<i64>,
    pub position: f64,
    pub space_id: Option<String>,
    pub favicon_url: Option<String>,
    pub theme_color: Option<String>,
    pub snapshot_file: Option<String>,
    pub origin: TabOrigin,
    pub received_key: Option<String>,
    pub received_from_device: Option<String>,
    pub pinned_key: Option<String>,
    pub is_private: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabPatch {
    pub url: Option<String>,
    pub title: Option<String>,
    pub favicon_url: Option<String>,
    pub theme_color: Option<String>,
    pub snapshot_file: Option<String>,
    pub pinned_key: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabSpaces {
    pub current: Option<String>,
    pub default_id: Option<String>,
    pub known: Vec<String>,
}

impl TabSpaces {
    #[must_use]
    pub fn is_split(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|current| self.known.contains(current))
    }

    #[must_use]
    pub fn space_of<'a>(&'a self, space_id: Option<&'a String>) -> Option<&'a String> {
        match space_id {
            Some(id) if self.known.contains(id) => Some(id),
            _ => self.default_id.as_ref(),
        }
    }

    #[must_use]
    pub fn belongs(&self, space_id: Option<&String>) -> bool {
        !self.is_split() || self.space_of(space_id) == self.current.as_ref()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClosedTab {
    pub tab: Tab,
    pub was_selected: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabsData {
    pub open: Vec<Tab>,
    pub privates: Vec<Tab>,
    pub selected_id: Option<String>,
    pub undo: Vec<Vec<ClosedTab>>,
    pub archive: Option<Vec<Tab>>,
    pub archived_count: u64,
    pub spaces: TabSpaces,
    pub received_keys: std::collections::HashSet<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Delta {
    pub put: Vec<Tab>,
    pub remove: Vec<String>,
    pub ended_pages: Vec<String>,
    pub clear_archived: bool,
}

impl Delta {
    fn put(&mut self, tab: &Tab) {
        if tab.is_private {
            return;
        }
        if let Some(existing) = self.put.iter_mut().find(|t| t.id == tab.id) {
            existing.clone_from(tab);
        } else {
            self.put.push(tab.clone());
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.put.is_empty()
            && self.remove.is_empty()
            && self.ended_pages.is_empty()
            && !self.clear_archived
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Received {
    pub key: String,
    pub from_device: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenRequest {
    pub url: String,
    pub title: Option<String>,
    pub origin: TabOrigin,
    pub is_private: bool,
    pub after: Option<String>,
    pub selecting: bool,
    pub space_id: Option<String>,
    pub received: Option<Received>,
    pub pinned_key: Option<String>,
}

impl OpenRequest {
    #[must_use]
    pub fn new(url: impl Into<String>, origin: TabOrigin) -> Self {
        Self {
            url: url.into(),
            title: None,
            origin,
            is_private: false,
            after: None,
            selecting: true,
            space_id: None,
            received: None,
            pinned_key: None,
        }
    }
}

#[must_use]
pub fn position_between(lower: Option<f64>, upper: Option<f64>) -> Option<f64> {
    match (lower, upper) {
        (None, None) => Some(0.0),
        (Some(lower), None) => Some(lower + POSITION_STEP),
        (None, Some(upper)) => Some(upper - POSITION_STEP),
        (Some(lower), Some(upper)) => {
            let middle = f64::midpoint(lower, upper);
            (middle > lower && middle < upper && upper - lower > 1e-6).then_some(middle)
        }
    }
}

fn by_position(a: &Tab, b: &Tab) -> std::cmp::Ordering {
    a.position.total_cmp(&b.position)
}

#[must_use]
pub fn recency_order(tabs: &[&Tab], selected_id: Option<&str>) -> Vec<Tab> {
    let mut sorted: Vec<Tab> = tabs.iter().map(|t| (*t).clone()).collect();
    sorted.sort_by(|lhs, rhs| {
        if lhs.id == rhs.id {
            return std::cmp::Ordering::Equal;
        }
        if Some(lhs.id.as_str()) == selected_id {
            return std::cmp::Ordering::Greater;
        }
        if Some(rhs.id.as_str()) == selected_id {
            return std::cmp::Ordering::Less;
        }
        lhs.last_active_ms
            .cmp(&rhs.last_active_ms)
            .then_with(|| by_position(lhs, rhs))
    });
    sorted
}

fn most_recent<'a>(tabs: impl Iterator<Item = &'a Tab>) -> Option<&'a Tab> {
    tabs.fold(None, |best: Option<&Tab>, tab| match best {
        Some(best) if tab.last_active_ms <= best.last_active_ms => Some(best),
        _ => Some(tab),
    })
}

fn insert_sorted(list: &mut Vec<Tab>, tab: Tab) {
    list.retain(|t| t.id != tab.id);
    let index = list
        .iter()
        .position(|t| t.position > tab.position)
        .unwrap_or(list.len());
    list.insert(index, tab);
}

fn renumber(list: &mut [Tab]) {
    let mut position = 0.0;
    for tab in list {
        tab.position = position;
        position += POSITION_STEP;
    }
}

fn end_position(list: &[Tab]) -> f64 {
    list.last()
        .map_or(0.0, |last| last.position + POSITION_STEP)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncomingTab {
    pub key: String,
    pub url: String,
    pub title: String,
    pub from_device: Option<String>,
    pub sent_ms: i64,
    pub space_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedTab {
    pub key: String,
    pub url: String,
    pub title: String,
    pub space_id: Option<String>,
    pub selecting: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinnedMatchKind {
    Tied,
    MovedOn,
    SameAddress,
}

#[must_use]
pub fn tab_for_remote<'a>(
    open: &'a [Tab],
    url: &str,
    space_id: Option<&str>,
    pinned_key: Option<&str>,
) -> Option<(&'a Tab, PinnedMatchKind)> {
    let in_space: Vec<&Tab> = open
        .iter()
        .filter(|t| t.space_id.as_deref() == space_id)
        .collect();
    if let Some(key) = pinned_key {
        let tied = in_space
            .iter()
            .filter(|t| t.pinned_key.as_deref() == Some(key))
            .fold(None, |best: Option<&Tab>, tab| match best {
                Some(best) if best.last_active_ms >= tab.last_active_ms => Some(best),
                _ => Some(tab),
            });
        if let Some(tied) = tied {
            let kind = if tied.url == url {
                PinnedMatchKind::Tied
            } else {
                PinnedMatchKind::MovedOn
            };
            return Some((tied, kind));
        }
    }
    in_space
        .into_iter()
        .find(|t| t.url == url && (pinned_key.is_none() || t.pinned_key.is_none()))
        .map(|t| (t, PinnedMatchKind::SameAddress))
}

#[must_use]
pub fn tab_matches_query(tab: &Tab, query: &str) -> bool {
    let needle = ardia_browsing_core::text::fold_diacritics(query.trim());
    if needle.is_empty() {
        return true;
    }
    let title = if tab.is_private {
        format!("Incognito {}", tab.title)
    } else {
        tab.title.clone()
    };
    ardia_browsing_core::text::fold_diacritics(&title).contains(&needle)
        || ardia_browsing_core::text::fold_diacritics(&tab.url).contains(&needle)
}

mod archive;
mod arrange;

#[cfg(test)]
mod tests;
