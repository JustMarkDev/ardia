pub const POSITION_STEP: f64 = 1024.0;
pub const UNDO_LIMIT: usize = 20;
pub const RECENT_TABS_LIMIT: usize = 8;
pub const ARCHIVE_CARD_THRESHOLD: usize = 8;
pub const ARCHIVE_RETENTION_MS: i64 = 90 * 24 * HOUR_MS;
pub const ARCHIVE_LIMIT: usize = 2000;
pub const MOST_MOVED_TABS: usize = 2000;
pub const MOST_SPACES: usize = 256;
const HOUR_MS: i64 = 3_600_000;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AutoArchiveInterval {
    OneHour,
    FourHours,
    TwelveHours,
    Day,
    ThreeDays,
    Week,
    Never,
}

impl AutoArchiveInterval {
    pub const ALL: [Self; 7] = [
        Self::OneHour,
        Self::FourHours,
        Self::TwelveHours,
        Self::Day,
        Self::ThreeDays,
        Self::Week,
        Self::Never,
    ];

    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::OneHour => "oneHour",
            Self::FourHours => "fourHours",
            Self::TwelveHours => "twelveHours",
            Self::Day => "day",
            Self::ThreeDays => "threeDays",
            Self::Week => "week",
            Self::Never => "never",
        }
    }

    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|interval| interval.key() == key)
    }

    #[must_use]
    pub const fn duration_ms(self) -> Option<i64> {
        match self {
            Self::OneHour => Some(HOUR_MS),
            Self::FourHours => Some(4 * HOUR_MS),
            Self::TwelveHours => Some(12 * HOUR_MS),
            Self::Day => Some(24 * HOUR_MS),
            Self::ThreeDays => Some(72 * HOUR_MS),
            Self::Week => Some(168 * HOUR_MS),
            Self::Never => None,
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
pub fn is_auto_archive_due(
    last_active_ms: i64,
    now: i64,
    interval: AutoArchiveInterval,
    viewed: bool,
) -> bool {
    match interval.duration_ms() {
        None => false,
        Some(_) if viewed || last_active_ms > now => false,
        Some(duration) => now.saturating_sub(last_active_ms) >= duration,
    }
}

#[must_use]
pub fn is_syncable_url(url: &str) -> bool {
    let lower = url.get(..8).map_or_default(str::to_ascii_lowercase);
    lower.starts_with("http://") || lower.starts_with("https://")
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
    let needle = fold(query.trim());
    if needle.is_empty() {
        return true;
    }
    let title = if tab.is_private {
        format!("Incognito {}", tab.title)
    } else {
        tab.title.clone()
    };
    fold(&title).contains(&needle) || fold(&tab.url).contains(&needle)
}

fn fold(text: &str) -> String {
    use icu_normalizer::DecomposingNormalizerBorrowed;
    use icu_properties::CodePointMapData;
    use icu_properties::props::{GeneralCategory, GeneralCategoryGroup};
    let categories = CodePointMapData::<GeneralCategory>::new();
    DecomposingNormalizerBorrowed::new_nfd()
        .normalize(text)
        .chars()
        .filter(|c| !GeneralCategoryGroup::Mark.contains(categories.get(*c)))
        .collect::<String>()
        .to_lowercase()
}

mod archive;
mod arrange;

#[cfg(test)]
mod tests;
