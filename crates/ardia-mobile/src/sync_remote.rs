use ardia_mobile_sync::companion::logins::{ViewLogin, ViewLoginOwner};
use ardia_mobile_sync::companion::pinned::{
    ViewPinned, ViewPinnedGroup, ViewPinnedSection, ViewPinnedTab, ViewPinnedTile,
};
use ardia_mobile_sync::companion::send_state::SendState;
use ardia_mobile_sync::companion::theme::{ThemeColor, ThemeLook, ThemeStop, ViewTheme};
use ardia_mobile_sync::companion::view::{
    BookmarkRoot, DeviceKind, ViewBookmark, ViewDevice, ViewDeviceTabs, ViewHistory, ViewLook,
    ViewProfile, ViewTab,
};
use ardia_mobile_sync::engine::FolderCheck;
use ardia_mobile_sync::{
    ChainStatus, FolderEntry, HistoryRemoval, LocalBrowsing, LocalFile, LocalTabRecord,
    LocalVisitRecord, ReceivedTab,
};

#[uniffi::remote(Record)]
pub struct FolderEntry {
    pub name: String,
    pub directory: bool,
    pub size: u64,
    pub modified_ms: Option<i64>,
    pub downloaded: bool,
}

#[uniffi::remote(Enum)]
pub enum LocalFile {
    State,
    Journal,
    Snapshot,
    Fresh,
}

#[uniffi::remote(Enum)]
pub enum FolderCheck {
    Matches,
    Mismatch,
    NoSyncData,
    Unavailable,
}

#[uniffi::remote(Enum)]
pub enum ChainStatus {
    Ok,
    Missing,
    Unavailable,
}

#[uniffi::remote(Enum)]
pub enum SendState {
    Published,
    Queued,
    PendingRecovery,
    Missing,
    MissingSpace,
    Oversized,
}

#[uniffi::remote(Record)]
pub struct LocalTabRecord {
    pub url: String,
    pub title: String,
    pub last_active_ms: i64,
    pub profile_sync_id: Option<String>,
}

#[uniffi::remote(Record)]
pub struct LocalVisitRecord {
    pub url: String,
    pub title: String,
    pub visited_at_ms: Vec<i64>,
    pub profile_sync_id: Option<String>,
}

#[uniffi::remote(Record)]
pub struct LocalBrowsing {
    pub device_name: String,
    pub tabs: Option<Vec<LocalTabRecord>>,
    pub visits: Option<Vec<LocalVisitRecord>>,
    pub fetched_due: Vec<String>,
}

#[uniffi::remote(Record)]
pub struct ReceivedTab {
    pub key: String,
    pub url: String,
    pub title: String,
    pub from_device: String,
    pub from_device_id: String,
    pub sent_at_ms: i64,
    pub profile_sync_id: String,
}

#[uniffi::remote(Record)]
pub struct HistoryRemoval {
    pub profile_sync_id: Option<String>,
    pub urls: Vec<String>,
    pub includes_unassigned: bool,
}

#[uniffi::remote(Enum)]
pub enum DeviceKind {
    Mac,
    Phone,
}

#[uniffi::remote(Record)]
pub struct ViewDevice {
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub last_seen: Option<i64>,
    pub is_current: bool,
    pub can_receive_tabs: bool,
}

#[uniffi::remote(Record)]
pub struct ViewTab {
    pub url: String,
    pub title: String,
}

#[uniffi::remote(Record)]
pub struct ViewDeviceTabs {
    pub device_id: String,
    pub device_name: String,
    pub kind: DeviceKind,
    pub tabs: Vec<ViewTab>,
    pub last_seen: Option<i64>,
}

#[uniffi::remote(Enum)]
pub enum BookmarkRoot {
    Bar,
    Other,
}

#[uniffi::remote(Record)]
pub struct ViewBookmark {
    pub key: String,
    pub title: String,
    pub url: Option<String>,
    pub added: f64,
    pub root: Option<BookmarkRoot>,
    pub children: Option<Vec<ViewBookmark>>,
}

#[uniffi::remote(Record)]
pub struct ViewHistory {
    pub url: String,
    pub title: String,
    pub visits: f64,
    pub last_visit: f64,
}

#[uniffi::remote(Record)]
pub struct ThemeColor {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

#[uniffi::remote(Record)]
pub struct ThemeStop {
    pub color: ThemeColor,
    pub x: f64,
    pub y: f64,
}

#[uniffi::remote(Record)]
pub struct ThemeLook {
    pub stops: Vec<ThemeStop>,
    pub intensity: f64,
    pub grain: f64,
    pub texture: String,
    pub translucency: f64,
    pub angle: f64,
}

#[uniffi::remote(Record)]
pub struct ViewTheme {
    pub colors: Vec<String>,
    pub dark_colors: Option<Vec<String>>,
    pub mode: String,
    pub look: ThemeLook,
    pub dark: Option<ThemeLook>,
}

#[uniffi::remote(Record)]
pub struct ViewPinnedTab {
    pub key: String,
    pub title: String,
    pub url: String,
    pub icon: Option<String>,
}

#[uniffi::remote(Record)]
pub struct ViewPinnedTile {
    pub tab: ViewPinnedTab,
    pub folder: Option<Vec<ViewPinnedTab>>,
}

#[uniffi::remote(Enum)]
pub enum ViewPinnedSection {
    Tab(ViewPinnedTab),
    Group(ViewPinnedGroup),
}

#[uniffi::remote(Record)]
pub struct ViewPinnedGroup {
    pub key: String,
    pub name: String,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub items: Vec<ViewPinnedSection>,
}

#[uniffi::remote(Record)]
pub struct ViewPinned {
    pub tiles: Vec<ViewPinnedTile>,
    pub sections: Vec<ViewPinnedSection>,
}

#[uniffi::remote(Record)]
pub struct ViewProfile {
    pub sync_id: String,
    pub name: String,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub is_default: bool,
    pub theme: Option<ViewTheme>,
    pub send_targets: Vec<String>,
    pub device_tabs: Vec<ViewDeviceTabs>,
    pub pinned: ViewPinned,
    pub bookmarks: Vec<ViewBookmark>,
    pub history: Vec<ViewHistory>,
    pub logins_owner: String,
}

#[uniffi::remote(Record)]
pub struct ViewLogin {
    pub origin: String,
    pub username: String,
    pub sealed: String,
}

#[uniffi::remote(Record)]
pub struct ViewLoginOwner {
    pub owner: String,
    pub logins: Vec<ViewLogin>,
}

#[uniffi::remote(Record)]
pub struct ViewLook {
    pub interface_style: Option<String>,
    pub appearance: Option<String>,
}
