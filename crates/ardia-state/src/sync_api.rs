use std::collections::BTreeMap;

use crate::{Millis, ProfileId};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SyncState {
    #[default]
    Off,
    Starting,
    Updating,
    Updated,
    Stalled,
    Offline,
    Locked,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeviceKind {
    #[default]
    Mac,
    Phone,
}

const GOOGLE_DRIVE_PREFIX: &str = "ardia-google-drive:";

pub fn google_drive_account(location: &str) -> Option<&str> {
    let account = location.strip_prefix(GOOGLE_DRIVE_PREFIX)?;
    ((1..=256).contains(&account.len())
        && account
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte)))
    .then_some(account)
}

pub fn google_drive_location(account: &str) -> String {
    format!("{GOOGLE_DRIVE_PREFIX}{account}")
}

pub const STALE_ICLOUD_DEFAULTS: [&str; 2] = [
    "Library/Mobile Documents/com~apple~CloudDocs/Ardia Sync",
    "Library/Mobile Documents/com~apple~CloudDocs/Netnyahoo Sync",
];

pub fn stale_icloud_default(platform: crate::platform_copy::Platform, path: &str) -> bool {
    if platform.is_mac() {
        return false;
    }
    let path = path.replace('\\', "/");
    let path = path.trim_end_matches('/');
    STALE_ICLOUD_DEFAULTS
        .iter()
        .any(|stale| path == *stale || path.ends_with(&format!("/{stale}")))
}

pub fn chosen_folder(
    platform: crate::platform_copy::Platform,
    path: Option<String>,
    has_sync_data: impl FnOnce(&str) -> bool,
) -> Option<String> {
    path.filter(|path| {
        !path.is_empty() && (!stale_icloud_default(platform, path) || has_sync_data(path))
    })
}

pub fn google_drive_offered() -> bool {
    crate::platform_copy::PLATFORM.is_mac()
        && option_env!("ARDIA_GOOGLE_DRIVE_MAC_LAB") == Some("1")
        && option_env!("ARDIA_GOOGLE_DRIVE_MAC_CLIENT_ID").is_some_and(|s| !s.is_empty())
        && option_env!("ARDIA_GOOGLE_DRIVE_MAC_CLIENT_SECRET").is_some_and(|s| !s.is_empty())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FolderInfo {
    pub path: String,
    pub default_path: String,
    pub icloud_available: bool,
    pub in_icloud: bool,
    pub exists: bool,
    pub writable: bool,
    pub has_sync_data: bool,
    pub drive_cleanup_pending: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncedDevice {
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub receives_tabs: bool,
    pub last_seen: Option<Millis>,
    pub current: bool,
    pub version: Option<String>,
    pub os: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SharesWith {
    pub name: String,
    pub added: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteProfile {
    pub sync_id: String,
    pub name: String,
    pub color: String,
    pub icon: Option<String>,
    pub shares_with: Option<SharesWith>,
    pub waiting: bool,
    pub shared_by_others: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteTab {
    pub url: String,
    pub title: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteTabs {
    pub device_id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub tabs: Vec<RemoteTab>,
    pub os: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SendTarget {
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub os: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncEngineView {
    pub state: SyncState,
    pub error: Option<String>,
    pub pending: u64,
    pub data_missing: bool,
    pub reseeding: bool,
    pub first_sync: bool,
    pub skipped_oversized: BTreeMap<&'static str, u64>,
    pub folder_info: Option<FolderInfo>,
    pub devices: Vec<SyncedDevice>,
    pub remote_profiles: Vec<RemoteProfile>,
    pub remote_tabs: BTreeMap<ProfileId, Vec<RemoteTabs>>,
    pub send_targets: BTreeMap<ProfileId, Vec<SendTarget>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PhraseProblem {
    WordCount(usize),
    UnknownWord(String),
    Checksum,
    Mismatch,
    NoData,
    Keychain,
    FolderMissing,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderRecreateResult {
    Recreated,
    Existing,
    CloudDriveOff,
    Exists,
    Busy,
    Locked,
    Failed(String),
    UploadFailed(String),
}

pub const CLOUD_DRIVE: &str = "iCloud Drive";
pub const TURN_ON_CLOUD_DRIVE: &str = "Turn on iCloud Drive in System Settings";

impl FolderRecreateResult {
    pub fn ok(&self) -> bool {
        matches!(
            self,
            FolderRecreateResult::Recreated | FolderRecreateResult::Existing
        )
    }

    pub fn message(&self, label: &str, computer: &str) -> Option<String> {
        match self {
            FolderRecreateResult::Recreated
            | FolderRecreateResult::Existing
            | FolderRecreateResult::UploadFailed(_) => None,
            FolderRecreateResult::CloudDriveOff => Some(format!(
                "{CLOUD_DRIVE} is off on this {computer}. {TURN_ON_CLOUD_DRIVE} to keep syncing."
            )),
            FolderRecreateResult::Exists => {
                Some("A folder already exists there. Sync will check it in a moment.".to_owned())
            }
            FolderRecreateResult::Busy => Some("Sync is busy. Try again in a moment.".to_owned()),
            FolderRecreateResult::Locked => {
                Some("Enter your recovery phrase before recreating the sync folder.".to_owned())
            }
            FolderRecreateResult::Failed(message) => Some(format!(
                "Couldn’t recreate the sync folder at {label}: {}.",
                message.trim_end_matches('.')
            )),
        }
    }
}

pub fn unavailable_folder_error(info: Option<&FolderInfo>, computer: &str) -> String {
    if info.is_some_and(|i| i.in_icloud && !i.icloud_available) {
        return format!(
            "{CLOUD_DRIVE} is off on this {computer}. {TURN_ON_CLOUD_DRIVE} to keep syncing."
        );
    }
    if info.is_some_and(|i| !i.exists) {
        return "The sync folder is missing. Reconnect its drive, wait for it to finish syncing, or recreate it to resume syncing.".to_owned();
    }
    "The sync folder isn’t available. Check that it’s still there and that Ardia can open it."
        .to_owned()
}

pub fn chain_missing_text(computer: &str) -> String {
    format!(
        "This device is out of sync. Sync may have been reset from another device, or the sync folder hasn’t finished syncing. Everything on this {computer} is kept, and sync carries on once its data is back. To set sync up again, choose Stop Syncing."
    )
}

pub const WORDS: usize = 24;

pub fn phrase_word_count(text: &str) -> usize {
    text.to_lowercase()
        .split(|c: char| !c.is_ascii_lowercase())
        .filter(|w| !w.is_empty())
        .count()
}

pub fn phrase_problem_text(problem: &PhraseProblem, secret_store: &str) -> String {
    match problem {
        PhraseProblem::WordCount(_) => "Recovery phrase must be exactly 24 words.".to_owned(),
        PhraseProblem::UnknownWord(word) => format!("“{word}” is not a valid recovery phrase word."),
        PhraseProblem::Checksum => "This recovery phrase is not valid. Please check for typos.".to_owned(),
        PhraseProblem::Mismatch => "This recovery phrase doesn’t match the synced data in this folder. Check the phrase, or choose the folder your other devices sync to.".to_owned(),
        PhraseProblem::NoData => "There’s no synced data in this folder yet. Choose the folder your other devices sync to, or wait for it to finish downloading.".to_owned(),
        PhraseProblem::Keychain => format!("Couldn’t save the sync key in {secret_store}."),
        PhraseProblem::FolderMissing => "The sync folder isn’t connected. Reconnect it or wait for it to finish syncing, then try again.".to_owned(),
        PhraseProblem::Unavailable => "Sync isn’t available in this build.".to_owned(),
    }
}

fn model_of(name: &str) -> String {
    let parts: Vec<&str> = name.split("’s ").flat_map(|p| p.split("'s ")).collect();
    let rest = parts.get(1..).map(|r| r.join("'s ")).unwrap_or_default();
    let rest = rest.trim();
    if rest.is_empty() {
        name.to_owned()
    } else {
        rest.to_owned()
    }
}

fn os_is(os: Option<&str>, family: &str) -> bool {
    os.and_then(|os| os.trim_start().get(..family.len()))
        .is_some_and(|head| head.eq_ignore_ascii_case(family))
}

fn named_or(name: &str, fallback: &str) -> String {
    match name.trim() {
        "" => fallback.to_owned(),
        name => name.to_owned(),
    }
}

pub fn device_label(kind: DeviceKind, name: &str) -> String {
    device_label_for(kind, name, None)
}

pub fn device_label_for(kind: DeviceKind, name: &str, os: Option<&str>) -> String {
    match kind {
        DeviceKind::Phone if os_is(os, "Android") => "Android".to_owned(),
        DeviceKind::Phone => "iPhone".to_owned(),
        DeviceKind::Mac if os_is(os, "Windows") => named_or(name, "PC"),
        DeviceKind::Mac if os_is(os, "Linux") => named_or(name, "Linux"),
        DeviceKind::Mac => model_of(name),
    }
}

pub fn device_symbol_for(kind: DeviceKind, name: &str, os: Option<&str>) -> &'static str {
    if kind == DeviceKind::Phone || !(os_is(os, "Windows") || os_is(os, "Linux")) {
        return device_symbol(kind, name);
    }
    let lower = name.to_lowercase();
    let laptop = [
        "laptop",
        "thinkpad",
        "xps",
        "surface laptop",
        "book",
        "zenbook",
        "spectre",
        "gram",
        "framework",
    ]
    .iter()
    .any(|hint| lower.contains(hint));
    if laptop {
        "laptopcomputer"
    } else {
        "desktopcomputer"
    }
}

pub fn cloud_provider_label(
    platform: crate::platform_copy::Platform,
    path: &str,
) -> Option<String> {
    use crate::platform_copy::Platform;
    let windows = platform == Platform::Windows;
    let separators: &[char] = if windows { &['/', '\\'] } else { &['/'] };
    let same = |part: &str, name: &str| {
        if windows {
            part.eq_ignore_ascii_case(name)
        } else {
            part == name
        }
    };
    let starts = |part: &str, prefix: &str| {
        part.get(..prefix.len())
            .is_some_and(|head| same(head, prefix))
    };
    let provider = |part: &str| -> Option<String> {
        match platform {
            Platform::Mac => (part == "com~apple~CloudDocs").then(|| CLOUD_DRIVE.to_owned()),
            _ if same(part, "OneDrive") => Some("OneDrive".to_owned()),
            _ if starts(part, "OneDrive - ") => {
                Some(format!("OneDrive - {}", &part["OneDrive - ".len()..]))
            }
            Platform::Windows if same(part, "iCloudDrive") => Some(CLOUD_DRIVE.to_owned()),
            Platform::Windows if same(part, "Dropbox") => Some("Dropbox".to_owned()),
            Platform::Windows if same(part, "Google Drive") || same(part, "My Drive") => {
                Some("Google Drive".to_owned())
            }
            _ => None,
        }
    };
    let mut parts = path.split(separators).filter(|part| !part.is_empty());
    let label = parts.by_ref().find_map(provider)?;
    let rest: Vec<&str> = parts
        .filter(|part| !(windows && same(part, "My Drive")))
        .collect();
    Some(
        std::iter::once(label.as_str())
            .chain(rest)
            .collect::<Vec<_>>()
            .join(" › "),
    )
}

pub fn device_symbol(kind: DeviceKind, name: &str) -> &'static str {
    if kind == DeviceKind::Phone {
        return "iphone";
    }
    let lower = name.to_lowercase();
    let desktop = ["imac", "mac mini", "mac studio", "mac pro"]
        .iter()
        .any(|model| {
            lower.match_indices(model).any(|(at, _)| {
                let before = lower[..at].chars().next_back();
                let after = lower[at + model.len()..].chars().next();
                before.is_none_or(|c| !c.is_alphanumeric() && c != '_')
                    && after.is_none_or(|c| !c.is_alphanumeric() && c != '_')
            })
        });
    if desktop {
        "desktopcomputer"
    } else {
        "laptopcomputer"
    }
}

pub fn device_detail(device: &SyncedDevice, ago: impl Fn(Millis) -> String) -> String {
    let seen = match device.last_seen {
        Some(at) if at != 0 => format!("last synced {}", ago(at)),
        _ => "hasn’t synced yet".to_owned(),
    };
    let mut parts = vec![seen];
    if let Some(version) = device.version.as_ref().filter(|v| !v.is_empty()) {
        parts.push(format!("Ardia {version}"));
    }
    if let Some(os) = device.os.as_ref().filter(|v| !v.is_empty()) {
        parts.push(os.clone());
    }
    parts.join(" · ")
}

pub fn status_line(
    state: SyncState,
    last_synced_at: Option<Millis>,
    pending: u64,
    ago: impl Fn(Millis) -> String,
    first_sync: bool,
) -> String {
    let since = last_synced_at.map(&ago);
    let line = match state {
        SyncState::Starting | SyncState::Updating | SyncState::Updated if first_sync => {
            "First sync in progress".to_owned()
        }
        SyncState::Starting => "Starting up".to_owned(),
        SyncState::Updating => "Updating".to_owned(),
        SyncState::Offline => match since {
            Some(since) => format!("Sync folder unavailable · last synced {since}"),
            None => "Sync folder unavailable".to_owned(),
        },
        SyncState::Stalled | SyncState::Locked => match since {
            Some(since) => format!("Not syncing · last synced {since}"),
            None => "Not syncing".to_owned(),
        },
        _ => match since {
            Some(since) if since != "just now" => format!("Updated {since}"),
            _ => "Updated just now".to_owned(),
        },
    };
    if pending == 0 {
        line
    } else {
        format!("{line} · waiting for {} to download", files(pending))
    }
}

impl SyncEngineView {
    pub fn status_line(
        &self,
        last_synced_at: Option<Millis>,
        pending: u64,
        ago: impl Fn(Millis) -> String,
    ) -> String {
        if self.skipped_oversized.is_empty() {
            return status_line(self.state, last_synced_at, pending, ago, self.first_sync);
        }
        let items: Vec<_> = self
            .skipped_oversized
            .iter()
            .map(|(kind, count)| format!("{count} {kind}{}", if *count == 1 { "" } else { "s" }))
            .collect();
        let warning = format!("{} too large to sync", items.join(", "));
        if self.state == SyncState::Updated && !self.first_sync {
            if pending == 0 {
                warning
            } else {
                format!("{warning} · waiting for {} to download", files(pending))
            }
        } else {
            let status = status_line(self.state, last_synced_at, pending, ago, self.first_sync);
            format!("{status} · {warning}")
        }
    }
}

fn files(pending: u64) -> String {
    if pending == 1 {
        "1 file".to_owned()
    } else {
        format!("{pending} files")
    }
}

pub fn looking_for_profiles(pending: u64) -> String {
    let looking = "Looking for the profiles on your other devices…";
    if pending == 0 {
        looking.to_owned()
    } else {
        format!("{looking} Waiting for {} to download.", files(pending))
    }
}

pub fn sharing_description(profile: &RemoteProfile) -> String {
    if profile.waiting {
        return "On your other devices. Waiting for the profile it shares data with to sync."
            .to_owned();
    }
    match &profile.shares_with {
        None => "On your other devices".to_owned(),
        Some(SharesWith { name, added: true }) => {
            format!("On your other devices. Shares data with {name}, which is added too.")
        }
        Some(SharesWith { name, added: false }) => {
            format!("On your other devices. Shares data with {name}.")
        }
    }
}

pub fn remote_profile_description(profile: &RemoteProfile) -> String {
    let sharing = sharing_description(profile);
    if !profile.shared_by_others {
        return sharing;
    }
    let sharing = if sharing.ends_with('.') {
        sharing
    } else {
        format!("{sharing}.")
    };
    format!("{sharing} To remove it, first remove the profiles that share its data.")
}

pub fn joined_message(
    found: usize,
    joining: bool,
    pending: u64,
    error: Option<&str>,
    computer: &str,
    syncs_passwords: bool,
) -> String {
    if found > 0 {
        let passwords = if syncs_passwords {
            " and passwords"
        } else {
            ""
        };
        return format!(
            "These profiles are on your other devices. Add them to this {computer} to sync their pinned tabs, bookmarks, history{passwords} here too."
        );
    }
    if let Some(error) = error {
        return error.to_owned();
    }
    if joining {
        return looking_for_profiles(pending);
    }
    format!("Every profile on your other devices is on this {computer} too.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_matches_the_old_sync_sheets() {
        assert_eq!(phrase_word_count("1. Abandon, ability  able"), 3);
        assert_eq!(
            phrase_problem_text(&PhraseProblem::UnknownWord("zz".into()), "the Keychain"),
            "“zz” is not a valid recovery phrase word."
        );
        assert_eq!(
            device_label(DeviceKind::Mac, "Mantra’s MacBook Pro"),
            "MacBook Pro"
        );
        assert_eq!(device_label(DeviceKind::Mac, "Studio"), "Studio");
        assert_eq!(device_label(DeviceKind::Phone, "x"), "iPhone");
        assert_eq!(
            device_label_for(DeviceKind::Phone, "Pixel", Some("android 15")),
            "Android"
        );
        assert_eq!(
            device_label_for(DeviceKind::Mac, " Ann’s Desktop ", Some("Windows 11")),
            "Ann’s Desktop"
        );
        assert_eq!(
            device_label_for(DeviceKind::Mac, "", Some("Windows 11")),
            "PC"
        );
        assert_eq!(
            device_label_for(DeviceKind::Mac, " ", Some("Linux 6.8")),
            "Linux"
        );
        assert_eq!(
            device_label_for(DeviceKind::Mac, "Mantra’s MacBook Pro", Some("macOS 26.1")),
            "MacBook Pro"
        );
        assert_eq!(
            device_symbol_for(DeviceKind::Mac, "Ann’s Desktop", Some("Windows 11")),
            "desktopcomputer"
        );
        assert_eq!(
            device_symbol_for(DeviceKind::Mac, "ThinkPad X1", Some("Linux")),
            "laptopcomputer"
        );
        assert_eq!(
            device_symbol_for(DeviceKind::Phone, "Pixel", Some("Android 15")),
            "iphone"
        );
        assert_eq!(
            device_symbol_for(DeviceKind::Mac, "MacBook Air", None),
            "laptopcomputer"
        );
        assert_eq!(
            device_symbol(DeviceKind::Mac, "Office Mac mini"),
            "desktopcomputer"
        );
        assert_eq!(
            device_symbol(DeviceKind::Mac, "MacBook Air"),
            "laptopcomputer"
        );
        assert_eq!(
            status_line(SyncState::Updated, None, 2, |_| "x".into(), false),
            "Updated just now · waiting for 2 files to download"
        );
        assert_eq!(
            status_line(
                SyncState::Locked,
                Some(1),
                0,
                |_| "5 minutes ago".into(),
                false
            ),
            "Not syncing · last synced 5 minutes ago"
        );
        assert_eq!(
            status_line(SyncState::Updated, Some(1), 0, |_| "x".into(), true),
            "First sync in progress"
        );
        assert_eq!(
            status_line(
                SyncState::Offline,
                Some(1),
                0,
                |_| "2 hours ago".into(),
                true
            ),
            "Sync folder unavailable · last synced 2 hours ago"
        );
        assert_eq!(
            FolderRecreateResult::Failed("Permission denied.".into())
                .message("iCloud Drive › Ardia Sync", "Mac")
                .as_deref(),
            Some(
                "Couldn’t recreate the sync folder at iCloud Drive › Ardia Sync: Permission denied."
            )
        );
        assert_eq!(
            FolderRecreateResult::UploadFailed("x".into()).message("a", "Mac"),
            None
        );
        assert_eq!(
            looking_for_profiles(1),
            "Looking for the profiles on your other devices… Waiting for 1 file to download."
        );
        let mut profile = RemoteProfile {
            shares_with: Some(SharesWith {
                name: "Work".into(),
                added: true,
            }),
            ..RemoteProfile::default()
        };
        assert_eq!(
            remote_profile_description(&profile),
            "On your other devices. Shares data with Work, which is added too."
        );
        profile.shares_with = None;
        profile.shared_by_others = true;
        assert_eq!(
            remote_profile_description(&profile),
            "On your other devices. To remove it, first remove the profiles that share its data."
        );
        let device = SyncedDevice {
            last_seen: Some(5),
            version: Some("0.3.0".into()),
            os: Some("macOS 26.1".into()),
            ..SyncedDevice::default()
        };
        assert_eq!(
            device_detail(&device, |_| "just now".into()),
            "last synced just now · Ardia 0.3.0 · macOS 26.1"
        );
    }
}
