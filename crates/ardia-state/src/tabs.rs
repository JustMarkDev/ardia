use crate::ids::{ContainerId, ProfileId, TabId, WindowId};
use crate::json::{self, Fields};
use crate::macros::string_enum;
use crate::model::{LiveItem, Millis, PageEngine, TabPage, TabPin, page_from_disk, pin_from_disk};
use crate::omnibox::url::{app_url_origin, display_host, strip_trailing_path_slash};
use ardia_theme::{IconTheme, RgbaColor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

fn zoom<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    let value = Value::deserialize(deserializer)?;
    Ok(value
        .as_f64()
        .filter(|z| z.is_finite() && *z > 0.0)
        .unwrap_or(1.0))
}

const fn one() -> f64 {
    1.0
}

fn serialize_page<S: Serializer>(page: &TabPage, serializer: S) -> Result<S::Ok, S::Error> {
    page.saved(false).serialize(serializer)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FindState {
    pub open: bool,
    pub query: String,
    pub count: Option<u32>,
    pub active: u32,
    pub replace: bool,
}

string_enum!(SecurityState { Unknown = "unknown", Secure = "secure", Insecure = "insecure", Dangerous = "dangerous", Internal = "internal" } default Unknown);
string_enum!(PermissionKind {
    Camera = "camera",
    Microphone = "microphone",
    Location = "location",
    Notifications = "notifications",
    Clipboard = "clipboard",
    Midi = "midi",
    Usb = "usb",
    Bluetooth = "bluetooth",
    Serial = "serial",
    Hid = "hid",
    ExternalApp = "externalApp",
    Downloads = "downloads",
    Other = "other",
} default Other);
string_enum!(AutofillKind { Address = "address", CreditCard = "creditCard", Password = "password" } default Address);

#[derive(Clone, Debug, PartialEq)]
pub enum SitePrompt {
    SavePassword {
        origin: String,
        username: String,
    },
    Autofill {
        kind: AutofillKind,
    },
    Permission {
        kind: PermissionKind,
        origin: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabLive {
    pub new_tab_home: Option<crate::new_tab_home::NewTabHome>,
    pub window_generation: u64,
    pub engine_tab_id: Option<String>,
    pub loading: bool,
    pub progress: f32,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub audible: bool,
    pub theme_color: Option<RgbaColor>,
    pub icon_theme: Option<IconTheme>,
    pub favicon_navigation: Option<u64>,
    pub security: SecurityState,
    pub unread_count: u32,
    pub blocked_requests: u32,
    pub blocked_popups: Vec<String>,
    pub prompts: Vec<SitePrompt>,
    pub find: FindState,
    pub peek: bool,
    pub fullscreen: bool,
    pub navigation: Option<String>,
    pub discarded: bool,
    pub opened_by_page: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tab {
    pub id: TabId,
    pub window_id: WindowId,
    pub profile_id: ProfileId,
    #[serde(skip)]
    pub profile_generation: u64,
    #[serde(deserialize_with = "url_from_disk")]
    pub url: String,
    #[serde(default, deserialize_with = "json::lenient")]
    pub title: String,
    #[serde(default, deserialize_with = "json::lenient")]
    pub favicon: Option<String>,
    #[serde(default, deserialize_with = "pin_from_disk")]
    pub pin: Option<TabPin>,
    #[serde(default, deserialize_with = "json::lenient")]
    pub muted: bool,
    #[serde(
        default = "one",
        deserialize_with = "zoom",
        serialize_with = "json::serialize_f64"
    )]
    pub zoom: f64,
    #[serde(default, deserialize_with = "json::lenient")]
    pub custom_title: Option<String>,
    #[serde(default, deserialize_with = "json::lenient")]
    pub custom_icon: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient"
    )]
    pub tile_letters: Option<String>,
    #[serde(default, deserialize_with = "pinned_url_from_disk")]
    pub pinned_url: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient"
    )]
    pub reopen_at_pinned_url: Option<bool>,
    #[serde(
        default,
        deserialize_with = "page_from_disk",
        serialize_with = "serialize_page"
    )]
    pub page: TabPage,
    #[serde(default, deserialize_with = "json::lenient")]
    pub opener_id: Option<TabId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient"
    )]
    pub close_return_to: Option<TabId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient"
    )]
    pub link_opener_id: Option<TabId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient_option"
    )]
    pub live_item: Option<LiveItem>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient"
    )]
    pub pin_key: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient_option"
    )]
    pub container_id: Option<ContainerId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient_option"
    )]
    pub engine: Option<PageEngine>,
    #[serde(
        default,
        skip_serializing_if = "json::is_false",
        serialize_with = "json::serialize_true",
        deserialize_with = "json::true_flag"
    )]
    pub chrome_opened: bool,
    #[serde(default, deserialize_with = "json::millis")]
    pub created_at: Millis,
    #[serde(default, deserialize_with = "json::millis")]
    pub last_active_at: Millis,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::option_millis"
    )]
    pub restored_at: Option<Millis>,
    #[serde(
        default,
        skip_serializing_if = "json::is_false",
        serialize_with = "json::serialize_true",
        deserialize_with = "json::true_flag"
    )]
    pub unseen: bool,
    #[serde(skip)]
    pub live: TabLive,
    #[serde(flatten)]
    pub extra: Fields,
}

pub fn same_page_key(a: &str, b: &str) -> bool {
    fn key(url: &str) -> (&str, &str) {
        let page = url.split_once('#').map_or(url, |(page, _)| page);
        let (path, query) = page.split_at(page.find('?').unwrap_or(page.len()));
        (path.strip_suffix('/').unwrap_or(path), query)
    }
    let (a_path, a_query) = key(a);
    let (b_path, b_query) = key(b);
    a_query == b_query && crate::omnibox::url::same_page(a_path, b_path)
}

pub fn single_line(text: &str) -> String {
    const BREAKS: [char; 7] = [
        '\r', '\n', '\u{2028}', '\u{2029}', '\u{0085}', '\u{000B}', '\u{000C}',
    ];
    if !text.contains(BREAKS) {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    for (i, piece) in text.split(BREAKS).enumerate() {
        let piece = if i == 0 {
            piece.trim_end()
        } else {
            piece.trim()
        };
        if piece.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(piece);
    }
    out.trim().to_owned()
}

fn url_label(url: &str) -> String {
    let rest = match url.find("://") {
        Some(at)
            if url[..at]
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
                && url[..at].starts_with(|c: char| c.is_ascii_alphabetic()) =>
        {
            &url[at + 3..]
        }
        _ => url,
    };
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    strip_trailing_path_slash(rest).to_owned()
}

impl Tab {
    pub fn awaits_page_address(&self) -> bool {
        self.url.is_empty() && self.live.opened_by_page
    }

    pub fn shows_new_tab(&self) -> bool {
        is_new_tab_url(&self.url) && !self.awaits_page_address()
    }

    pub fn differs_only_in_page_details(&self, other: &Tab) -> bool {
        let Tab {
            id,
            window_id,
            profile_id,
            profile_generation,
            container_id,
            url,
            title: _,
            favicon: _,
            pin,
            muted: _,
            zoom,
            custom_title,
            custom_icon,
            tile_letters,
            pinned_url,
            reopen_at_pinned_url,
            page,
            opener_id,
            close_return_to,
            link_opener_id,
            live_item,
            pin_key,
            engine,
            chrome_opened,
            created_at,
            last_active_at: _,
            restored_at,
            unseen: _,
            live,
            extra,
        } = self;
        !live.peek
            && !other.live.peek
            && url.is_empty() == other.url.is_empty()
            && *id == other.id
            && *window_id == other.window_id
            && *profile_id == other.profile_id
            && *profile_generation == other.profile_generation
            && *container_id == other.container_id
            && *pin == other.pin
            && zoom.to_bits() == other.zoom.to_bits()
            && *custom_title == other.custom_title
            && *custom_icon == other.custom_icon
            && *tile_letters == other.tile_letters
            && *pinned_url == other.pinned_url
            && *reopen_at_pinned_url == other.reopen_at_pinned_url
            && *page == other.page
            && *opener_id == other.opener_id
            && *close_return_to == other.close_return_to
            && *link_opener_id == other.link_opener_id
            && *live_item == other.live_item
            && *pin_key == other.pin_key
            && *engine == other.engine
            && *chrome_opened == other.chrome_opened
            && *created_at == other.created_at
            && *restored_at == other.restored_at
            && *extra == other.extra
    }

    pub fn new(
        id: TabId,
        window_id: WindowId,
        profile_id: ProfileId,
        url: impl Into<String>,
        now: Millis,
    ) -> Self {
        let url = app_new_tab_address(url.into());
        let page = if url.is_empty() {
            TabPage::IDLE
        } else {
            TabPage::loaded_at(&url)
        };
        Tab {
            id,
            window_id,
            profile_id,
            profile_generation: 0,
            url,
            title: String::new(),
            favicon: None,
            pin: None,
            muted: false,
            zoom: 1.0,
            custom_title: None,
            custom_icon: None,
            tile_letters: None,
            pinned_url: None,
            reopen_at_pinned_url: None,
            page,
            opener_id: None,
            close_return_to: None,
            link_opener_id: None,
            live_item: None,
            pin_key: None,
            container_id: None,
            engine: None,
            chrome_opened: false,
            created_at: now,
            last_active_at: now,
            restored_at: None,
            unseen: false,
            live: TabLive::default(),
            extra: Fields::new(),
        }
    }

    pub(crate) fn move_to_window(&mut self, window: &WindowId) {
        if self.window_id != *window {
            self.window_id = window.clone();
            self.live.new_tab_home = None;
            self.live.window_generation += 1;
        }
    }

    pub(crate) fn move_to_profile(&mut self, profile: ProfileId) {
        if self.profile_id != profile {
            self.profile_id = profile;
            self.container_id = None;
            self.live.new_tab_home = None;
            self.profile_generation += 1;
        }
    }

    pub fn apply_snapshot(&mut self, snapshot: TabSnapshot, now: Millis) {
        self.url = snapshot.url;
        self.title = snapshot.title;
        self.favicon = snapshot.favicon;
        self.pin = snapshot.pin;
        self.muted = snapshot.muted;
        self.zoom = snapshot.zoom;
        self.custom_title = snapshot.custom_title;
        self.custom_icon = snapshot.custom_icon;
        self.pinned_url = snapshot.pinned_url;
        self.engine = snapshot.engine;
        self.tile_letters = snapshot.tile_letters;
        self.reopen_at_pinned_url = snapshot.reopen_at_pinned_url;
        self.profile_id = snapshot.profile_id;
        self.container_id = snapshot.container_id;
        if let Some(last) = snapshot.last_active_at {
            self.last_active_at = last;
            self.restored_at = Some(now);
        }
        self.extra = snapshot.extra;
    }

    pub fn is_pinned(&self) -> bool {
        self.pin.is_some()
    }

    pub fn favicon_reported(&self) -> bool {
        self.live.favicon_navigation.is_some()
            && self.live.favicon_navigation == self.page.navigation_seq()
    }

    pub fn has_live_favicon(&self) -> bool {
        self.live.engine_tab_id.is_some() || self.favicon_reported()
    }

    pub fn favicon_cleared(&self) -> bool {
        self.favicon.is_none() && self.favicon_reported()
    }

    pub fn is_unloaded(&self) -> bool {
        self.page.is_asleep() && !self.live.discarded
    }

    pub fn holds_page(&self) -> bool {
        self.page.has_page() || (self.page.is_asleep() && self.live.discarded)
    }

    pub fn is_incognito(&self) -> bool {
        self.profile_id.is_incognito()
    }

    pub fn pin_key(&self) -> &str {
        self.pin_key.as_deref().unwrap_or(self.id.as_str())
    }

    pub fn pin_home(&self) -> &str {
        self.pinned_url
            .as_deref()
            .filter(|u| !u.is_empty())
            .unwrap_or(&self.url)
    }

    pub fn own_title(&self) -> String {
        let title = match self.custom_title.as_deref().filter(|t| !t.is_empty()) {
            Some(custom) => custom,
            None if is_placeholder_title(&self.title, &self.url) => "",
            None => &self.title,
        };
        single_line(title)
    }

    pub fn display_title(&self) -> String {
        let own = self.own_title();
        if !own.is_empty() {
            return own;
        }
        if !self.url.is_empty() {
            let label = url_label(&self.url);
            if !label.is_empty() {
                return label;
            }
        }
        "New Tab".to_owned()
    }

    pub fn label(&self) -> String {
        if let Some(custom) = self.custom_title.as_deref().filter(|t| !t.is_empty()) {
            return custom.to_owned();
        }
        if self.url.is_empty() {
            return "New Tab".to_owned();
        }
        if let Some(app) = app_url_origin(&self.url) {
            return app;
        }
        match url::Url::parse(&self.url) {
            Ok(parsed) if parsed.scheme() == "file" => {
                if !self.title.is_empty() {
                    return self.title.clone();
                }
                let name = parsed
                    .path_segments()
                    .and_then(|mut s| s.next_back())
                    .unwrap_or("");
                match percent_encoding::percent_decode_str(name).decode_utf8() {
                    Ok(decoded) => decoded.into_owned(),
                    Err(_) => self.url.clone(),
                }
            }
            Ok(parsed) => {
                let host = parsed.host_str().map(display_host).unwrap_or_default();
                let host = host.strip_prefix("www.").unwrap_or(&host).to_owned();
                if !host.is_empty() {
                    host
                } else if !self.title.is_empty() {
                    self.title.clone()
                } else {
                    self.url.clone()
                }
            }
            Err(_) => {
                if self.title.is_empty() {
                    self.url.clone()
                } else {
                    self.title.clone()
                }
            }
        }
    }

    pub fn tooltip(&self) -> String {
        if self.url.is_empty() {
            self.display_title()
        } else {
            format!("{}\n{}", self.display_title(), self.url)
        }
    }

    pub fn snapshot(&self) -> TabSnapshot {
        TabSnapshot {
            url: self.url.clone(),
            title: self.title.clone(),
            favicon: self.favicon.clone(),
            pin: self.pin.clone(),
            muted: self.muted,
            zoom: self.zoom,
            custom_title: self.custom_title.clone(),
            custom_icon: self.custom_icon.clone(),
            pinned_url: self.pinned_url.clone(),
            engine: self.engine,
            tile_letters: self.tile_letters.clone(),
            reopen_at_pinned_url: self.reopen_at_pinned_url,
            profile_id: self.profile_id.clone(),
            container_id: self.container_id.clone(),
            last_active_at: Some(self.last_active_at),
            extra: Fields::new(),
        }
    }

    pub fn row_is_valid(row: &Value) -> bool {
        let Some(fields) = row.as_object() else {
            return false;
        };
        json::own_id(fields.get("id"))
            && json::own_id(fields.get("windowId"))
            && json::own_id(fields.get("profileId"))
            && json::string(fields.get("url"))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabSnapshot {
    #[serde(deserialize_with = "url_from_disk")]
    pub url: String,
    #[serde(default, deserialize_with = "json::lenient")]
    pub title: String,
    #[serde(default, deserialize_with = "json::lenient")]
    pub favicon: Option<String>,
    #[serde(default, deserialize_with = "pin_from_disk")]
    pub pin: Option<TabPin>,
    #[serde(default, deserialize_with = "json::lenient")]
    pub muted: bool,
    #[serde(
        default = "one",
        deserialize_with = "zoom",
        serialize_with = "json::serialize_f64"
    )]
    pub zoom: f64,
    #[serde(default, deserialize_with = "json::lenient")]
    pub custom_title: Option<String>,
    #[serde(default, deserialize_with = "json::lenient")]
    pub custom_icon: Option<String>,
    #[serde(default, deserialize_with = "pinned_url_from_disk")]
    pub pinned_url: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient_option"
    )]
    pub engine: Option<PageEngine>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient"
    )]
    pub tile_letters: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient"
    )]
    pub reopen_at_pinned_url: Option<bool>,
    pub profile_id: ProfileId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient_option"
    )]
    pub container_id: Option<ContainerId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::option_millis"
    )]
    pub last_active_at: Option<Millis>,
    #[serde(flatten)]
    pub extra: Fields,
}

impl TabSnapshot {
    pub fn row_is_valid(row: &Value) -> bool {
        row.as_object()
            .is_some_and(|f| json::string(f.get("url")) && json::string(f.get("profileId")))
    }
}

pub use ardia_omnibox::new_tab::{NEW_TAB_ADDRESS, app_new_tab_address, is_new_tab_address};

pub const BLANK_ADDRESS: &str = "about:blank";

pub fn is_blank_address(url: &str) -> bool {
    url.is_empty() || url == BLANK_ADDRESS
}

pub fn is_new_tab_url(url: &str) -> bool {
    url.is_empty() || is_new_tab_address(url)
}

fn url_from_disk<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    String::deserialize(deserializer).map(app_new_tab_address)
}

fn pinned_url_from_disk<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    json::lenient::<D, Option<String>>(deserializer).map(|url| url.map(app_new_tab_address))
}

pub fn is_placeholder_title(title: &str, url: &str) -> bool {
    title == BLANK_ADDRESS && (is_blank_address(url) || is_new_tab_address(url))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pinned_page_preserves_query_slashes() {
        assert!(!same_page_key(
            "https://a.example/x?q=/",
            "https://a.example/x?q="
        ));
        assert!(!same_page_key(
            "https://a.example/x?q=/#top",
            "https://a.example/x?q=#bottom"
        ));
    }

    #[test]
    fn pinned_page_ignores_path_slashes_and_fragments() {
        assert!(same_page_key("https://a.example/x/", "https://a.example/x"));
        assert!(same_page_key(
            "https://a.example/x/?q=1",
            "https://a.example/x?q=1"
        ));
        assert!(same_page_key(
            "chrome://flags/#experiments",
            "ardia://flags"
        ));
        assert!(same_page_key(
            "https://a.example/x#one",
            "https://a.example/x#two"
        ));
    }

    fn real_tab() -> Value {
        json!({
            "createdAt": 1795624452665u64, "customIcon": null, "customTitle": null, "engine": "chromium", "favicon": "https://x/f.ico",
            "id": "tab-mwb3icp3gkxs-3", "lastActiveAt": 1795656501578u64, "muted": false, "openerId": null, "page": {"kind": "idle"},
            "pin": {"as": "tile"}, "pinnedUrl": "https://mail.example/", "profileId": "default", "restoredAt": 1795624452665u64,
            "title": "Inbox", "url": "https://mail.example/inbox", "windowId": "w-mwwc6vmmx98j-2p", "zoom": 1
        })
    }

    #[test]
    fn a_blank_page_title_never_shows_on_a_new_tab() {
        let titled = |url: &str, title: &str| {
            let mut tab = Tab::new(
                TabId::new("t"),
                WindowId::new("w"),
                ProfileId::default_profile(),
                url,
                0,
            );
            tab.title = title.into();
            tab
        };
        for url in ["", "about:blank", "ardia://newtab"] {
            assert_eq!(titled(url, "about:blank").own_title(), "", "{url}");
        }
        assert_eq!(titled("", "about:blank").display_title(), "New Tab");
        assert_eq!(
            titled("https://example.com/", "about:blank").own_title(),
            "about:blank"
        );
        assert!(is_blank_address(""));
        assert!(is_blank_address("about:blank"));
        assert!(!is_blank_address("https://example.com/"));
    }

    #[test]
    fn a_blank_tab_a_page_opened_waits_for_its_address_instead_of_showing_new_tab() {
        let blank = |by_page: bool, url: &str| {
            let mut tab = Tab::new(
                TabId::new("t"),
                WindowId::new("w"),
                ProfileId::default_profile(),
                url,
                0,
            );
            tab.live.opened_by_page = by_page;
            tab
        };
        assert!(blank(false, "").shows_new_tab());
        assert!(blank(false, "ardia://newtab").shows_new_tab());
        assert!(!blank(false, "").awaits_page_address());
        assert!(blank(true, "").awaits_page_address());
        assert!(!blank(true, "").shows_new_tab());
        assert!(!blank(true, "https://script.google.com/").awaits_page_address());
        assert!(!blank(true, "https://script.google.com/").shows_new_tab());
        assert!(blank(true, "ardia://newtab").shows_new_tab());
    }

    #[test]
    fn every_spelling_of_the_new_tab_address_is_ardias_new_tab_page() {
        for url in [
            "ardia://newtab",
            "ardia://newtab/",
            "ARDIA://NewTab?from=menu",
            "chrome://newtab",
            "chrome://newtab/",
            "CHROME://NEWTAB/",
            "chrome://newtab/#most-visited",
            "chrome-native://newtab/",
            " chrome://newtab/ ",
        ] {
            assert!(is_new_tab_address(url), "{url}");
            assert!(is_new_tab_url(url), "{url}");
            assert_eq!(
                app_new_tab_address(url.to_owned()),
                NEW_TAB_ADDRESS,
                "{url}"
            );
        }
        for url in [
            "about:blank",
            "chrome://newtab-page/",
            "chrome://newtabs",
            "ardia://newtab-footer",
            "chrome://new-tab-page/",
            "chrome://history/",
            "chrome:newtab",
            "chrome://newtabé",
            "https://newtab.example/",
            "chrome-extension://abc/newtab.html",
        ] {
            assert!(!is_new_tab_address(url), "{url}");
            assert!(!is_new_tab_url(url), "{url}");
            assert_eq!(app_new_tab_address(url.to_owned()), url);
        }
        assert!(is_new_tab_url(""));
        assert!(!is_new_tab_address(""));
        assert!(is_placeholder_title("about:blank", "chrome://newtab/"));
    }

    #[test]
    fn a_saved_chromium_new_tab_row_loads_as_ardias_new_tab_page() {
        let mut row = real_tab();
        row["url"] = json!("chrome://newtab/");
        row["pinnedUrl"] = json!("chrome-native://newtab");
        let tab: Tab = serde_json::from_value(row).unwrap();
        assert_eq!(tab.url, NEW_TAB_ADDRESS);
        assert_eq!(tab.pinned_url.as_deref(), Some(NEW_TAB_ADDRESS));
        let snapshot: TabSnapshot = serde_json::from_value(json!({
            "url": "CHROME://NEWTAB", "title": "New Tab", "profileId": "default",
            "pinnedUrl": "chrome://newtab/"
        }))
        .unwrap();
        assert_eq!(snapshot.url, NEW_TAB_ADDRESS);
        assert_eq!(snapshot.pinned_url.as_deref(), Some(NEW_TAB_ADDRESS));
        let kept: Tab = serde_json::from_value(real_tab()).unwrap();
        assert_eq!(kept.url, "https://mail.example/inbox");
        assert_eq!(kept.pinned_url.as_deref(), Some("https://mail.example/"));
        let mut odd = real_tab();
        odd["pinnedUrl"] = json!(7);
        let odd: Tab = serde_json::from_value(odd).unwrap();
        assert_eq!(odd.pinned_url, None);
    }

    #[test]
    fn an_engine_new_tab_address_settles_as_ardias_new_tab_page() {
        use crate::actions::{Action, NewTab, PageUpdate};
        let store = crate::BrowserStore::in_memory(
            crate::BrowserState::default(),
            crate::ids::IdGen::with_launch("ntp"),
        );
        store
            .dispatch(Action::OpenWindow {
                kind: crate::windows::WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .expect("a window");
        let window = store
            .read(|state| state.windows.keys().next().cloned())
            .expect("a window");
        let opened = |url: &str| {
            store
                .dispatch(Action::NewTab {
                    window: window.clone(),
                    tab: NewTab {
                        url: Some(url.to_owned()),
                        ..NewTab::default()
                    },
                })
                .expect("a tab")
                .tab
                .expect("a new tab")
        };
        let url_of = |tab: &TabId| store.snapshot().tab(tab.as_str()).unwrap().url.clone();
        let page = opened("https://example.com/");
        store
            .dispatch(Action::UpdatePage {
                tab: page.clone(),
                update: PageUpdate {
                    url: Some("chrome://newtab/".into()),
                    ..PageUpdate::default()
                },
            })
            .expect("updated");
        assert_eq!(url_of(&page), NEW_TAB_ADDRESS);
        assert_eq!(url_of(&opened("chrome://newtab/")), NEW_TAB_ADDRESS);
        assert_eq!(url_of(&opened("chrome-native://newtab")), NEW_TAB_ADDRESS);
    }

    #[test]
    fn real_tab_rows_round_trip() {
        let tab: Tab = serde_json::from_value(real_tab()).unwrap();
        assert!(tab.is_pinned());
        assert_eq!(tab.engine, Some(PageEngine::Chromium));
        assert_eq!(tab.pin_home(), "https://mail.example/");
        let out = serde_json::to_value(&tab).unwrap();
        for key in [
            "id",
            "windowId",
            "profileId",
            "url",
            "title",
            "favicon",
            "pin",
            "muted",
            "zoom",
            "customTitle",
            "customIcon",
            "pinnedUrl",
            "page",
            "openerId",
            "createdAt",
            "lastActiveAt",
            "restoredAt",
            "engine",
        ] {
            assert_eq!(out[key], real_tab()[key], "{key}");
        }
        assert!(out.get("unseen").is_none() && out.get("chromeOpened").is_none());
    }

    #[test]
    fn broken_fields_fall_back_without_dropping_the_tab() {
        let tab: Tab = serde_json::from_value(json!({"id": "t", "windowId": "w", "profileId": "p", "url": "", "title": 4, "zoom": -2, "pin": {"as": "x"}, "engine": "gecko", "page": 9})).unwrap();
        assert_eq!(
            (tab.title.as_str(), tab.zoom, tab.pin.is_none(), tab.engine),
            ("", 1.0, true, None)
        );
        assert!(Tab::row_is_valid(
            &json!({"id": "t", "windowId": "w", "profileId": "p", "url": "x"})
        ));
        assert!(!Tab::row_is_valid(
            &json!({"id": "__proto__", "windowId": "w", "profileId": "p", "url": "x"})
        ));
        assert!(!Tab::row_is_valid(
            &json!({"id": "t", "windowId": "w", "profileId": "p"})
        ));
    }

    #[test]
    fn tab_url_label_trims_only_a_final_path_slash() {
        assert_eq!(url_label("https://a.example/x/"), "a.example/x");
        assert_eq!(url_label("https://a.example/x?q=/"), "a.example/x?q=/");
        assert_eq!(url_label("https://a.example/x#/foo/"), "a.example/x#/foo/");
    }

    #[test]
    fn labels_and_titles_follow_the_sidebar_rules() {
        let mut tab = Tab::new(
            TabId::new("t"),
            WindowId::new("w"),
            ProfileId::default_profile(),
            "https://www.github.com/ardia",
            0,
        );
        assert_eq!(tab.label(), "github.com");
        assert_eq!(tab.display_title(), "github.com/ardia");
        tab.title = "Ardia\non GitHub".into();
        assert_eq!(tab.display_title(), "Ardia on GitHub");
        tab.custom_title = Some("Code".into());
        assert_eq!(tab.label(), "Code");
        let blank = Tab::new(
            TabId::new("b"),
            WindowId::new("w"),
            ProfileId::default_profile(),
            "",
            0,
        );
        assert_eq!(
            (blank.label().as_str(), blank.display_title().as_str()),
            ("New Tab", "New Tab")
        );
        let file = Tab::new(
            TabId::new("f"),
            WindowId::new("w"),
            ProfileId::default_profile(),
            "file:///Users/me/My%20Notes.txt",
            0,
        );
        assert_eq!(file.label(), "My Notes.txt");
        let app = Tab::new(
            TabId::new("a"),
            WindowId::new("w"),
            ProfileId::default_profile(),
            "ardia://settings/tabs",
            0,
        );
        assert_eq!(app.label(), "ardia://settings");
        assert_eq!(single_line("  a \r\n\r\n b  "), "a b");
        assert_eq!(single_line("plain  text"), "plain  text");
    }

    #[test]
    fn snapshots_keep_restorable_fields() {
        let tab: Tab = serde_json::from_value(real_tab()).unwrap();
        let snap = tab.snapshot();
        assert_eq!(snap.profile_id, tab.profile_id);
        assert_eq!(snap.last_active_at, Some(1795656501578));
        let value = serde_json::to_value(&snap).unwrap();
        assert!(TabSnapshot::row_is_valid(&value));
        let back: TabSnapshot = serde_json::from_value(value).unwrap();
        assert_eq!(back, snap);
    }

    #[test]
    fn only_a_tab_s_own_page_details_count_as_page_details() {
        let before = Tab::new(
            TabId::new("t"),
            WindowId::new("w"),
            ProfileId::default_profile(),
            "https://mail.example/",
            0,
        );
        let changed = |edit: fn(&mut Tab)| {
            let mut after = before.clone();
            edit(&mut after);
            before.differs_only_in_page_details(&after)
        };
        assert!(changed(|t| t.title = "Inbox (3)".into()));
        assert!(changed(|t| t.favicon = Some("data:icon".into())));
        assert!(changed(|t| t.live.unread_count = 3));
        assert!(changed(|t| t.live.audible = true));
        assert!(changed(|t| t.live.loading = true));
        assert!(changed(|t| t.url = "https://mail.example/inbox".into()));
        assert!(
            !changed(|t| t.pin = Some(TabPin::Row)),
            "a pin moves the row between lanes"
        );
        assert!(
            !changed(|t| t.engine = Some(PageEngine::Chromium)),
            "children inherit an opener's engine"
        );
        assert!(
            !changed(|t| t.url.clear()),
            "an opener's empty address decides its children's engine"
        );
        assert!(
            !changed(|t| t.live.peek = true),
            "a Peek tab's icon is drawn on its source row"
        );
        assert!(!changed(|t| t.opener_id = Some(TabId::new("o"))));
        assert!(!changed(|t| t.custom_title = Some("Mail".into())));
    }

    #[test]
    fn a_tab_round_trips_its_container_and_a_tab_without_one_stays_unlabelled() {
        let plain: Tab = serde_json::from_value(real_tab()).unwrap();
        assert_eq!(plain.container_id, None);
        let plain_out = serde_json::to_value(&plain).unwrap();
        assert!(plain_out.get("containerId").is_none());
        assert!(
            serde_json::to_value(plain.snapshot())
                .unwrap()
                .get("containerId")
                .is_none()
        );

        let mut walled = real_tab();
        walled["containerId"] = json!("p-1-work");
        let walled: Tab = serde_json::from_value(walled).unwrap();
        assert_eq!(
            walled.container_id.as_ref().map(ContainerId::as_str),
            Some("p-1-work")
        );
        let back: Tab = serde_json::from_value(serde_json::to_value(&walled).unwrap()).unwrap();
        assert_eq!(back, walled);
        let snapshot = walled.snapshot();
        assert_eq!(snapshot.container_id, walled.container_id);
        let snapshot_back: TabSnapshot =
            serde_json::from_value(serde_json::to_value(&snapshot).unwrap()).unwrap();
        assert_eq!(
            snapshot_back.container_id.as_ref().map(ContainerId::as_str),
            Some("p-1-work")
        );
    }

    #[test]
    fn a_tab_that_moves_to_another_profile_leaves_its_container_behind() {
        let mut tab = Tab::new(
            TabId::new("t"),
            WindowId::new("w"),
            ProfileId::new("a"),
            "",
            0,
        );
        tab.container_id = Some(ContainerId::new("a-work"));
        tab.move_to_profile(ProfileId::new("b"));
        assert_eq!(tab.container_id, None);
    }
}
