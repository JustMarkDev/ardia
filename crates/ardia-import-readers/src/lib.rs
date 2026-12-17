#[cfg(unix)]
pub use ardia_fs::beneath;

pub mod arc_extras;
pub mod arc_sidebar;
pub mod chromium_autofill;
pub mod chromium_history;
pub mod chromium_search_engine;
pub mod chromium_secrets;
pub mod chromium_sessions;
pub mod csv;
#[cfg(target_os = "macos")]
pub mod dia_sidebar;
#[cfg(windows)]
pub mod dpapi;
pub mod extensions;
pub mod favicons;
pub mod firefox;
pub mod firefox_logins;
pub use ardia_fs::opened_file;
pub mod plist;
#[cfg(target_os = "macos")]
pub mod safari;
#[cfg(target_os = "macos")]
pub mod safari_cookies;
pub mod sqlite;
pub mod zen;
pub mod zip;

#[cfg(unix)]
#[path = "platform/unix.rs"]
mod file;
#[cfg(windows)]
#[path = "platform/windows.rs"]
mod file;
#[cfg(not(any(unix, windows)))]
#[path = "platform/unsupported.rs"]
mod file;

#[cfg(target_os = "macos")]
#[path = "platform/macos.rs"]
mod disk_access;
#[cfg(not(target_os = "macos"))]
#[path = "platform/fallback.rs"]
mod disk_access;

pub use disk_access::{open_full_disk_access_settings, safari_has_access};

use zeroize::Zeroizing;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImportedTab {
    pub url: String,
    pub title: String,
    pub pinned: bool,
    pub custom_title: Option<String>,
    pub group_id: Option<String>,
    pub split_id: Option<String>,
    pub window_index: usize,
    pub active: bool,
    pub last_active: Option<f64>,
    pub container: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportedTabGroup {
    pub id: String,
    pub title: String,
    pub color: String,
    pub collapsed: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OpenTabs {
    pub tabs: Vec<ImportedTab>,
    pub groups: Vec<ImportedTabGroup>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PinNode {
    pub title: String,
    pub url: Option<String>,
    pub page_title: Option<String>,
    pub role: Option<String>,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub children: Vec<PinNode>,
}

pub const SPLIT_ROLE: &str = "split";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedFavicon {
    pub page: String,
    pub icon: String,
    pub png: String,
}

impl PinNode {
    pub fn is_folder(&self) -> bool {
        self.url.is_none()
    }

    pub fn link_count(&self) -> usize {
        match &self.url {
            Some(_) => 1,
            None => self.children.iter().map(PinNode::link_count).sum(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpaceSuggestion {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
    pub emoji: Option<String>,
    pub icon: Option<String>,
    pub profile_id: String,
    pub pinned: Vec<PinNode>,
    pub tabs: Vec<ImportedTab>,
    pub theme: Option<String>,
    pub container: Option<i64>,
    pub open_groups: Vec<PinNode>,
    pub favorites: Vec<ImportedTab>,
}

fn pin_links(nodes: &[PinNode], out: &mut Vec<String>) {
    for node in nodes {
        match &node.url {
            Some(url) => out.push(url.clone()),
            None => pin_links(&node.children, out),
        }
    }
}

fn bookmark_links(node: &ardia_import_core::BookmarkNode, out: &mut Vec<String>) {
    if let Some(url) = &node.url {
        out.push(url.clone());
    }
    for child in node.children.iter().flatten() {
        bookmark_links(child, out);
    }
}

pub fn favicon_pages(
    bookmarks: Option<&ardia_import_core::BookmarkNode>,
    favorites: &[ImportedTab],
    spaces: &[SpaceSuggestion],
    tabs: &[ImportedTab],
) -> Vec<String> {
    let mut out: Vec<String> = favorites.iter().map(|t| t.url.clone()).collect();
    for space in spaces {
        pin_links(&space.pinned, &mut out);
        out.extend(space.tabs.iter().map(|t| t.url.clone()));
        pin_links(&space.open_groups, &mut out);
        out.extend(space.favorites.iter().map(|t| t.url.clone()));
    }
    out.extend(tabs.iter().map(|t| t.url.clone()));
    if let Some(root) = bookmarks {
        for child in root.children.iter().flatten() {
            if child.role.as_deref() == Some("toolbar") {
                bookmark_links(child, &mut out);
            }
        }
    }
    out
}

pub fn hex(red: f64, green: f64, blue: f64) -> String {
    let byte = |v: f64| {
        let clamped = if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        };
        (clamped * 255.0).round() as u8
    };
    format!("#{:02X}{:02X}{:02X}", byte(red), byte(green), byte(blue))
}

impl SpaceSuggestion {
    pub fn pinned_count(&self) -> usize {
        self.pinned.iter().map(PinNode::link_count).sum()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct HistoryEntry {
    pub url: String,
    pub title: String,
    pub visits: u32,
    pub last_visit_ms: f64,
}

impl HistoryEntry {
    pub fn wire(&self) -> serde_json::Value {
        serde_json::json!({ "u": self.url, "t": self.title, "n": self.visits, "l": self.last_visit_ms })
    }
}

#[derive(Clone, PartialEq)]
pub struct Credential {
    pub url: String,
    pub username: String,
    pub password: Zeroizing<String>,
    pub realm: Option<String>,
}

impl std::fmt::Debug for Credential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credential")
            .field("url", &self.url)
            .field("username", &self.username)
            .field("realm", &self.realm)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq)]
pub struct ImportedCard {
    pub name: Option<String>,
    pub number: Zeroizing<String>,
    pub exp_month: Option<u32>,
    pub exp_year: Option<u32>,
    pub nickname: Option<String>,
}

impl std::fmt::Debug for ImportedCard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImportedCard")
            .field("name", &self.name)
            .field("nickname", &self.nickname)
            .finish_non_exhaustive()
    }
}

pub fn card_digit_count(number: &str) -> Option<usize> {
    let mut digits = 0;
    for c in number.chars() {
        match c {
            '0'..='9' => digits += 1,
            ' ' | '-' => {}
            _ => return None,
        }
    }
    (12..=19).contains(&digits).then_some(digits)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ImportedAddress {
    pub name: Option<String>,
    pub organization: Option<String>,
    pub street: Option<String>,
    pub city: Option<String>,
    pub state: Option<String>,
    pub postal_code: Option<String>,
    pub country: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
}

impl ImportedAddress {
    fn fields(&self) -> [(&'static str, &Option<String>); 9] {
        [
            ("name", &self.name),
            ("organization", &self.organization),
            ("street", &self.street),
            ("city", &self.city),
            ("state", &self.state),
            ("postalCode", &self.postal_code),
            ("country", &self.country),
            ("phone", &self.phone),
            ("email", &self.email),
        ]
    }

    pub fn is_empty(&self) -> bool {
        self.fields().iter().all(|(_, value)| value.is_none())
    }
}

pub fn cards_wire(cards: &[ImportedCard]) -> Zeroizing<String> {
    autofill_wire(&[], cards)
}

pub fn autofill_wire(addresses: &[ImportedAddress], cards: &[ImportedCard]) -> Zeroizing<String> {
    let places: Vec<serde_json::Value> = addresses
        .iter()
        .filter(|address| !address.is_empty())
        .map(|address| {
            let mut entry = serde_json::Map::new();
            for (key, value) in address.fields() {
                if let Some(value) = value {
                    entry.insert(key.to_owned(), serde_json::json!(value));
                }
            }
            serde_json::Value::Object(entry)
        })
        .collect();
    let list: Vec<serde_json::Value> = cards
        .iter()
        .filter(|card| card_digit_count(&card.number).is_some())
        .map(|card| {
            let digits: String = card.number.chars().filter(char::is_ascii_digit).collect();
            let mut entry = serde_json::json!({ "number": digits });
            if let Some(name) = &card.name {
                entry["name"] = serde_json::json!(name);
            }
            if let Some(month) = card.exp_month {
                entry["expMonth"] = serde_json::json!(month);
            }
            if let Some(year) = card.exp_year {
                entry["expYear"] = serde_json::json!(year);
            }
            if let Some(nickname) = &card.nickname {
                entry["nickname"] = serde_json::json!(nickname);
            }
            entry
        })
        .collect();
    Zeroizing::new(serde_json::json!({ "addresses": places, "cards": list }).to_string())
}

pub fn payment_cards(data: &[u8]) -> Result<Vec<ImportedCard>, String> {
    let top: serde_json::Value =
        serde_json::from_slice(data).map_err(|_| "PaymentCards.json is malformed".to_owned())?;
    let rows = top
        .get("payment_cards")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    let text = |row: &serde_json::Value, key: &str| {
        row.get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let int = |row: &serde_json::Value, key: &str| {
        row.get(key).and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
                .and_then(|n| u32::try_from(n).ok())
        })
    };
    Ok(rows
        .iter()
        .filter_map(|row| {
            let number = Zeroizing::new(row.get("card_number")?.as_str()?.to_owned());
            card_digit_count(&number)?;
            Some(ImportedCard {
                name: text(row, "cardholder_name"),
                number,
                exp_month: int(row, "card_expiration_month").filter(|m| (1..=12).contains(m)),
                exp_year: int(row, "card_expiration_year")
                    .filter(|y| *y > 0)
                    .map(|y| if y < 100 { 2000 + y } else { y }),
                nickname: text(row, "card_name"),
            })
        })
        .collect())
}

pub const PROFILE_FILE_BYTES: u64 = 64 * 1024 * 1024;

pub fn open_regular(path: &std::path::Path) -> std::io::Result<(std::fs::File, std::fs::Metadata)> {
    let file = file::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    Ok((file, meta))
}

pub fn confirmed_absent(path: &std::path::Path) -> bool {
    matches!(std::fs::metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

pub fn read_regular(path: &std::path::Path, limit: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let (file, _) = open_regular(path)?;
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "too large",
        ));
    }
    Ok(bytes)
}

pub fn is_web_url(url: &str) -> bool {
    let lower = url.trim_start().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

pub const WEBKIT_EPOCH_OFFSET_SECONDS: i64 = 11_644_473_600;
pub const MAXIMUM_TIMESTAMP_MS: f64 = 9.0e15;

pub fn bounded_timestamp_ms(ms: f64) -> Option<f64> {
    (ms.is_finite() && ms.abs() < MAXIMUM_TIMESTAMP_MS).then_some(ms)
}

pub fn webkit_to_unix_ms(micros: i64) -> Option<f64> {
    if micros <= 0 {
        return None;
    }
    bounded_timestamp_ms((micros as f64 / 1000.0) - (WEBKIT_EPOCH_OFFSET_SECONDS as f64 * 1000.0))
}

pub const FULL_DISK_ACCESS_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles";

#[cfg(any(test, feature = "test-hooks"))]
pub fn fixture(path: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../packages/import/fixtures")
        .join(path)
}

#[cfg(feature = "test-hooks")]
pub fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[cfg(any(test, feature = "test-hooks"))]
fn linked(made: std::io::Result<()>) -> bool {
    match made {
        Ok(()) => true,
        Err(problem) => {
            assert!(
                file::missing_link_privilege(&problem),
                "the test link was made: {problem}"
            );
            false
        }
    }
}

#[cfg(test)]
pub(crate) fn link_file(target: &std::path::Path, link: &std::path::Path) -> bool {
    linked(file::symlink_file(target, link))
}

#[cfg(feature = "test-hooks")]
pub fn link_dir(target: &std::path::Path, link: &std::path::Path) -> bool {
    linked(file::symlink_dir(target, link))
}

#[cfg(feature = "test-hooks")]
pub const WINDOWS_ARC_FOLDER: &str =
    "AppData/Local/Packages/TheBrowserCompany.Arc_ttt1ap7aakyb4/LocalCache/Local/Arc";

#[cfg(test)]
mod card_tests {
    use super::*;

    #[test]
    fn export_cards_keep_valid_numbers_and_their_details() {
        let data = std::fs::read(fixture("safari/Safari Export/PaymentCards.json")).unwrap();
        let cards = payment_cards(&data).unwrap();
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].name.as_deref(), Some("Alex Example"));
        assert_eq!(cards[0].number.as_str(), "4111 1111 1111 1111");
        assert_eq!(
            (cards[0].exp_month, cards[0].exp_year),
            (Some(4), Some(2030))
        );
        assert_eq!(cards[0].nickname.as_deref(), Some("Travel"));
        assert_eq!(cards[1].nickname.as_deref(), Some("Test card"));
        assert!(cards_wire(&cards).contains("\"number\":\"4111111111111111\""));
        assert!(format!("{cards:?}").find("4111").is_none());
    }
}
