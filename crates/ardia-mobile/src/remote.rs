use ardia_mobile_store::bookmarks::{Bookmark, BookmarkKind};
use ardia_mobile_store::downloads::{
    DownloadCursor, DownloadRecord, DownloadState, DownloadsChange,
};
use ardia_mobile_store::hidden_elements::HiddenElement;
use ardia_mobile_store::history::{
    HistoryChange, HistoryDay, HistoryDays, HistoryRow, Transition, Visit, VisitCursor, VisitInput,
};
use ardia_mobile_store::navigation::{NavigationCommit, NavigationOutcome, TabNavigation};
use ardia_mobile_store::outbox::OutboxAction;
use ardia_mobile_store::reading_list::ReadingItem;
use ardia_mobile_store::rows::ArchiveCursor;
use ardia_mobile_store::tab_groups::{TabGroup, TidyOutcome};
use ardia_mobile_store::tabs::Received;
use ardia_mobile_store::{
    AutoArchiveInterval, OpenRequest, SettingKey, SettingValue, Tab, TabAction, TabOrigin,
    TabPatch, TabSpaces, TabsDeck, TabsSnapshot,
};
use ardia_omnibox::safety::{DisplayUrl, UrlKind, UrlSource, ValidatedUrl};

#[uniffi::remote(Enum)]
pub enum TabOrigin {
    Typed,
    Search,
    Link,
    Sync,
    Share,
    Sent,
}

#[uniffi::remote(Enum)]
pub enum AutoArchiveInterval {
    OneHour,
    FourHours,
    TwelveHours,
    Day,
    ThreeDays,
    Week,
    Never,
}

#[uniffi::remote(Record)]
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

#[uniffi::remote(Record)]
pub struct TabPatch {
    pub url: Option<String>,
    pub title: Option<String>,
    pub favicon_url: Option<String>,
    pub theme_color: Option<String>,
    pub snapshot_file: Option<String>,
    pub pinned_key: Option<String>,
}

#[uniffi::remote(Record)]
pub struct TabSpaces {
    pub current: Option<String>,
    pub default_id: Option<String>,
    pub known: Vec<String>,
}

#[uniffi::remote(Record)]
pub struct Received {
    pub key: String,
    pub from_device: Option<String>,
}

#[uniffi::remote(Record)]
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

#[uniffi::remote(Enum)]
pub enum TabAction {
    Open {
        request: OpenRequest,
    },
    Select {
        id: Option<String>,
    },
    Update {
        id: String,
        patch: TabPatch,
    },
    Close {
        id: String,
    },
    Archive {
        ids: Vec<String>,
        undoable: bool,
    },
    ClosePrivate {
        ids: Vec<String>,
    },
    CloseAllPrivate,
    CloseAll,
    ForgetAll,
    ReopenLastClosed,
    RestoreArchived {
        id: String,
    },
    DeleteArchived {
        ids: Vec<String>,
    },
    ClearArchive,
    MoveToSpace {
        id: String,
        space_id: Option<String>,
    },
    MoveTabsToSpace {
        ids: Vec<String>,
        space_id: Option<String>,
    },
    Move {
        id: String,
        before: Option<String>,
    },
    RunAutoArchive {
        interval: AutoArchiveInterval,
        in_use: Vec<String>,
    },
}

#[uniffi::remote(Record)]
pub struct TabsSnapshot {
    pub revision: u64,
    pub open: Vec<Tab>,
    pub privates: Vec<Tab>,
    pub selected_id: Option<String>,
    pub archived_count: u64,
    pub can_reopen: bool,
    pub spaces: TabSpaces,
}

#[uniffi::remote(Record)]
pub struct TabsDeck {
    pub revision: u64,
    pub order: Vec<Tab>,
    pub stack: Vec<String>,
    pub selected_id: Option<String>,
    pub can_reopen: bool,
    pub spaces: TabSpaces,
    pub archived_count: u64,
}

#[uniffi::remote(Record)]
pub struct TabGroup {
    pub id: String,
    pub name: String,
    pub collapsed: bool,
    pub is_private: bool,
    pub tab_ids: Vec<String>,
}

#[uniffi::remote(Record)]
pub struct TidyOutcome {
    pub group_ids: Vec<String>,
    pub created: u32,
    pub tabs: u32,
}

#[uniffi::remote(Record)]
pub struct ArchiveCursor {
    pub archived_at_ms: i64,
    pub id: String,
}

#[uniffi::remote(Enum)]
pub enum SettingKey {
    AutoArchiveInterval,
    NightShade,
    AdaptiveDarkSites,
    SwipeNavigation,
    AppLinks,
    SearchSuggestions,
    SearchEngine,
    CustomSiteSearches,
    CollapseBottomBar,
    AutoOpenKeyboard,
    FinishedOnboarding,
    OnboardingStep,
    ArchiveCardShown,
    SwipeHintShown,
    DeckGrid,
    Color,
    CustomTheme,
    PresetThemes,
    DynamicColors,
    MaterialYou,
    BarMatchesPage,
    BarTint,
    TintNewTabMenu,
    InterfaceStyle,
    SchemeChoice,
    ReaderSizeStep,
    KeyboardHeights,
    ReaderSerif,
    ReaderTheme,
    PageBorder,
    PageCornerRadius,
    GlassClarity,
    AutoPictureInPicture,
    KeepsPlaying,
    MiniPlayer,
    MiniPlayerEverySpace,
    MediaSkipSeconds,
    ClearDataOnExit,
    ClearDataOnExitPending,
    HiddenHistory,
    BlockingEnabled,
    BlockingAds,
    BlockingTrackers,
    BlockingCookieBanners,
    BlockingExemptHosts,
    FilterSelection,
    MyFilters,
    TranslateLanguage,
    PageSummaries,
    TalkToMe,
    TalkToMeVoice,
    TalkToMeSpeed,
    TelemetrySharing,
    LegacySettled,
}

#[uniffi::remote(Record)]
pub struct ReadingItem {
    pub url: String,
    pub title: String,
    pub added_ms: i64,
    pub read_ms: Option<i64>,
}

#[uniffi::remote(Record)]
pub struct HiddenElement {
    pub host: String,
    pub selector: String,
    pub added_ms: i64,
}

#[uniffi::remote(Enum)]
pub enum SettingValue {
    Bool(bool),
    Number(f64),
    Text(String),
    Unset,
}

#[uniffi::remote(Enum)]
pub enum Transition {
    Typed,
    Link,
    BackForward,
    FormSubmit,
    Restored,
    Other,
}

#[uniffi::remote(Record)]
pub struct NavigationCommit {
    pub tab_id: String,
    pub navigation_id: u64,
    pub url: String,
    pub title: String,
    pub favicon_url: Option<String>,
    pub transition: Transition,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub committed_ms: i64,
}

#[uniffi::remote(Record)]
pub struct TabNavigation {
    pub can_go_back: bool,
    pub can_go_forward: bool,
}

#[uniffi::remote(Record)]
pub struct NavigationOutcome {
    pub revision: u64,
    pub tab_changed: bool,
    pub visit_id: Option<i64>,
    pub navigation: TabNavigation,
}

#[uniffi::remote(Record)]
pub struct VisitInput {
    pub url: String,
    pub title: String,
    pub transition: Transition,
    pub space_id: Option<String>,
    pub visited_ms: i64,
    pub is_private: bool,
}

#[uniffi::remote(Record)]
pub struct Visit {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub visited_ms: i64,
    pub space_id: Option<String>,
    pub transition: Transition,
}

#[uniffi::remote(Record)]
pub struct HistoryRow {
    pub url: String,
    pub title: String,
    pub visits: u32,
    pub last_visit_ms: i64,
}

#[uniffi::remote(Record)]
pub struct VisitCursor {
    pub visited_ms: i64,
    pub id: i64,
}

#[uniffi::remote(Record)]
pub struct HistoryDay {
    pub day_start_ms: i64,
    pub visits: Vec<Visit>,
}

#[uniffi::remote(Record)]
pub struct HistoryDays {
    pub days: Vec<HistoryDay>,
    pub next: Option<VisitCursor>,
}

#[uniffi::remote(Enum)]
pub enum HistoryChange {
    Added { visit: Visit },
    Amended { visit: Visit, previous_url: String },
    RemovedVisits { ids: Vec<i64> },
    RemovedUrls { urls: Vec<String> },
    RemovedRange { from_ms: i64, to_ms: i64 },
    Reset,
}

#[uniffi::remote(Enum)]
pub enum BookmarkKind {
    Folder,
    Bookmark,
}

#[uniffi::remote(Record)]
pub struct Bookmark {
    pub id: String,
    pub parent_id: Option<String>,
    pub space_id: Option<String>,
    pub kind: BookmarkKind,
    pub title: String,
    pub url: Option<String>,
    pub position: f64,
    pub updated_ms: i64,
}

#[uniffi::remote(Enum)]
pub enum DownloadState {
    Running,
    Finished,
    Failed,
    Cancelled,
}

#[uniffi::remote(Record)]
pub struct DownloadRecord {
    pub id: String,
    pub source_url: String,
    pub file_name: String,
    pub mime_type: Option<String>,
    pub expected_bytes: Option<i64>,
    pub received_bytes: i64,
    pub state: DownloadState,
    pub failure: Option<String>,
    pub started_ms: i64,
    pub finished_ms: Option<i64>,
}

#[uniffi::remote(Record)]
pub struct DownloadCursor {
    pub started_ms: i64,
    pub id: String,
}

#[uniffi::remote(Enum)]
pub enum DownloadsChange {
    Put { record: DownloadRecord },
    Removed { ids: Vec<String> },
}

#[uniffi::remote(Enum)]
pub enum OutboxAction {
    Open {
        url: String,
    },
    AddTab {
        url: String,
        title: String,
        space_id: Option<String>,
    },
    SendToMac {
        url: String,
        title: String,
        device_id: String,
        space_id: Option<String>,
    },
    SaveBookmark {
        url: String,
        title: String,
        space_id: Option<String>,
    },
}

#[uniffi::remote(Enum)]
pub enum UrlSource {
    Typed,
    Pasted,
    DeepLinkSigned,
    DeepLinkUnsigned,
    DefaultBrowser,
    ShareExtension,
    ActionExtension,
    Widget,
    Intent,
    Handoff,
    Sync,
    Outbox,
    Page,
}

#[uniffi::remote(Enum)]
pub enum UrlKind {
    Web,
    Internal,
    ExternalApp { scheme: String },
}

#[uniffi::remote(Record)]
pub struct DisplayUrl {
    pub text: String,
    pub host: String,
    pub host_unicode: String,
    pub host_is_lookalike: bool,
    pub is_secure: bool,
}

#[uniffi::remote(Record)]
pub struct ValidatedUrl {
    pub url: String,
    pub kind: UrlKind,
    pub from_another_app: bool,
    pub display: DisplayUrl,
}
