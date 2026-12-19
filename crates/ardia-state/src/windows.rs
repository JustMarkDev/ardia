use crate::ids::{ProfileId, TabId, WindowId};
use crate::json::{self, Fields};
use crate::macros::string_enum;
use crate::model::{Frame, Millis, TabLayout};
use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

string_enum!(WindowKind {
    Main = "main",
    Incognito = "private",
    LittleArdia = "small",
    Settings = "settings",
    Import = "import",
    Onboarding = "onboarding",
} default Main);

impl WindowKind {
    pub const fn is_saved(self) -> bool {
        matches!(self, WindowKind::Main)
    }

    pub const fn has_tabs(self) -> bool {
        matches!(
            self,
            WindowKind::Main | WindowKind::Incognito | WindowKind::LittleArdia
        )
    }

    pub const fn shows_sidebar(self) -> bool {
        matches!(self, WindowKind::Main | WindowKind::Incognito)
    }
}

fn saved_kind<'de, D: Deserializer<'de>>(deserializer: D) -> Result<WindowKind, D::Error> {
    let _ = Value::deserialize(deserializer)?;
    Ok(WindowKind::Main)
}

fn active_tabs<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<IndexMap<ProfileId, TabId>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    Ok(value
        .as_object()
        .map(|fields| {
            fields
                .iter()
                .filter_map(|(profile, tab)| {
                    Some((ProfileId::new(profile), TabId::new(tab.as_str()?)))
                })
                .collect()
        })
        .unwrap_or_default())
}

fn frame<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Frame>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    Ok(Frame::deserialize(value).ok())
}

#[derive(Clone, Debug, PartialEq)]
pub enum Popover {
    SiteControls,
    Zoom,
    Downloads,
    Extensions,
    Share,
    Cast(TabId, i32),
    History,
    BlockedPopups,
    Prompt { index: usize },
    ProfileMenu,
    Custom(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum CommandBarPlacementState {
    #[default]
    Field,
    Centred,
}

#[derive(Clone, Debug, PartialEq)]
pub enum NewTabTarget {
    List,
    Group(crate::ids::GroupId),
    Into(TabId),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommandBarState {
    pub open: bool,
    pub initial_text: String,
    pub new_tab: Option<NewTabTarget>,
    pub placement: CommandBarPlacementState,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PeekCard {
    pub tab_id: TabId,
    pub source_tab_id: Option<TabId>,
    pub click_px: Option<[f32; 2]>,
}

string_enum!(ToastKind { Info = "info", Undo = "undo", Error = "error" } default Info);

#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub id: u64,
    pub kind: ToastKind,
    pub message: String,
    pub action: Option<String>,
    pub icon: Option<String>,
    pub created_at: Millis,
    pub expires_at: Option<Millis>,
}

pub const TOAST_ACTION_MS: i64 = 4_000;
static NEXT_TOAST: AtomicU64 = AtomicU64::new(1);

pub fn next_toast_id() -> u64 {
    NEXT_TOAST.fetch_add(1, Ordering::Relaxed)
}

pub const MAX_TOASTS: usize = 3;
pub const NEW_TAB_TOAST_ACTION: &str = "showNewTab:";
pub const UNDO_CLEAR_TOAST_ACTION: &str = "undoClearTabs";

impl Toast {
    pub fn is_twin_of(&self, other: &Toast) -> bool {
        if self.undoes_the_last_clear() && other.undoes_the_last_clear() {
            return true;
        }
        self.kind == other.kind
            && self.message == other.message
            && self.icon == other.icon
            && (self.action == other.action || (self.opens_a_tab() && other.opens_a_tab()))
    }

    fn undoes_the_last_clear(&self) -> bool {
        self.kind == ToastKind::Undo && self.action.as_deref() == Some(UNDO_CLEAR_TOAST_ACTION)
    }

    fn opens_a_tab(&self) -> bool {
        self.action
            .as_deref()
            .is_some_and(|action| action.starts_with(NEW_TAB_TOAST_ACTION))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowChrome {
    pub engine_window: Option<String>,
    pub sidebar_peeking: bool,
    pub pager_offset: f32,
    pub selection: Vec<TabId>,
    pub selection_anchor: Option<TabId>,
    pub popover: Option<Popover>,
    pub popover_generation: u64,
    pub command_bar: CommandBarState,
    pub peek: Option<PeekCard>,
    pub toasts: VecDeque<Toast>,
    pub downloads_open: bool,
    pub link_pointer: Option<[f64; 2]>,
    pub link_app: Option<String>,
    pub strip_detours: IndexMap<ProfileId, crate::strip_mode::StripDetour>,
    pub strip_returns: IndexMap<ProfileId, TabId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserWindow {
    pub id: WindowId,
    #[serde(default, deserialize_with = "saved_kind")]
    pub kind: WindowKind,
    pub profile_id: ProfileId,
    pub tab_ids: Vec<TabId>,
    #[serde(default, deserialize_with = "active_tabs")]
    pub active_tab_ids: IndexMap<ProfileId, TabId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient_option"
    )]
    pub tab_layout: Option<TabLayout>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient_option"
    )]
    pub auto_hide_tabs: Option<bool>,
    #[serde(default, deserialize_with = "frame")]
    pub frame: Option<Frame>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "frame"
    )]
    pub restored_frame: Option<Frame>,
    #[serde(
        default,
        skip_serializing_if = "json::is_false",
        serialize_with = "json::serialize_true",
        deserialize_with = "json::true_flag"
    )]
    pub maximized: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::option_millis"
    )]
    pub full_screen: Option<Millis>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient"
    )]
    pub display: Option<String>,
    #[serde(default, deserialize_with = "json::millis")]
    pub created_at: Millis,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient"
    )]
    pub opens_behind: Option<WindowId>,
    #[serde(
        default,
        skip_serializing_if = "IndexMap::is_empty",
        deserialize_with = "json::lenient"
    )]
    pub profiles_left_at: IndexMap<ProfileId, Millis>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "json::lenient"
    )]
    pub emptied_profiles: Vec<EmptiedProfile>,
    #[serde(
        default,
        skip_serializing_if = "crate::docks::Docks::is_empty",
        deserialize_with = "json::lenient"
    )]
    pub docks: crate::docks::Docks,
    #[serde(skip)]
    pub chrome: WindowChrome,
    #[serde(flatten)]
    pub extra: Fields,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmptiedProfile {
    pub profile_id: ProfileId,
    pub window_id: WindowId,
}

pub const LAST_WINDOW_PLACEMENT: &str = "lastWindowPlacement";

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowPlacement {
    pub frame: Frame,
    #[serde(default)]
    pub maximized: bool,
}

pub const LEGACY_WINDOW_KEYS: [&str; 3] = ["incognito", "sidebarOpen", "chromeWindow"];

impl BrowserWindow {
    pub fn lists_closed_from(&self, profile: &ProfileId, closed_in: Option<&WindowId>) -> bool {
        *profile == self.profile_id
            || closed_in.is_some_and(|closed_in| {
                self.emptied_profiles
                    .iter()
                    .any(|e| e.profile_id == *profile && e.window_id == *closed_in)
            })
    }

    pub fn new(id: WindowId, kind: WindowKind, profile_id: ProfileId, now: Millis) -> Self {
        BrowserWindow {
            id,
            kind,
            profile_id,
            tab_ids: Vec::new(),
            active_tab_ids: IndexMap::new(),
            tab_layout: None,
            auto_hide_tabs: None,
            frame: None,
            restored_frame: None,
            maximized: false,
            full_screen: None,
            display: None,
            created_at: now,
            opens_behind: None,
            profiles_left_at: IndexMap::new(),
            emptied_profiles: Vec::new(),
            docks: crate::docks::Docks::default(),
            chrome: WindowChrome::default(),
            extra: Fields::new(),
        }
    }

    pub fn active_tab(&self) -> Option<&TabId> {
        self.active_tab_ids.get(&self.profile_id)
    }

    pub fn is_full_screen(&self) -> bool {
        self.full_screen.is_some()
    }

    pub fn row_is_valid(row: &Value) -> bool {
        let Some(fields) = row.as_object() else {
            return false;
        };
        json::own_id(fields.get("id"))
            && json::own_id(fields.get("profileId"))
            && json::string_list(fields.get("tabIds"))
            && fields
                .get("activeTabIds")
                .and_then(Value::as_object)
                .is_some_and(|active| active.values().all(Value::is_string))
    }

    pub fn push_toast(&mut self, toast: Toast) {
        if let Some(shown) = self.chrome.toasts.iter().find(|shown| shown.id == toast.id) {
            let updated = Toast {
                created_at: shown.created_at,
                ..toast
            };
            self.chrome
                .toasts
                .retain(|shown| shown.id == updated.id || !shown.is_twin_of(&updated));
            if let Some(shown) = self
                .chrome
                .toasts
                .iter_mut()
                .find(|shown| shown.id == updated.id)
            {
                *shown = updated;
            }
            return;
        }
        self.chrome.toasts.retain(|shown| !shown.is_twin_of(&toast));
        self.chrome.toasts.push_back(toast);
        while self.chrome.toasts.len() > MAX_TOASTS {
            let older = self.chrome.toasts.len() - 1;
            let oldest_passing = self
                .chrome
                .toasts
                .iter()
                .take(older)
                .position(|shown| shown.expires_at.is_some())
                .unwrap_or(0);
            self.chrome.toasts.remove(oldest_passing);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn both_shell_window_shapes_load_as_main_windows() {
        let webui: BrowserWindow = serde_json::from_value(json!({
            "activeTabIds": {"default": "tab-1", "p-2": "tab-2"}, "createdAt": 1795624452665u64, "frame": [0, 90, 1512, 859],
            "id": "w-1", "kind": "main", "profileId": "p-2", "tabIds": ["tab-1", "tab-2"]
        }))
        .unwrap();
        assert_eq!(webui.kind, WindowKind::Main);
        assert_eq!(webui.active_tab().map(TabId::as_str), Some("tab-2"));
        let native: BrowserWindow = serde_json::from_value(json!({
            "activeTabIds": {"default": "tab-1"}, "id": "w-2", "profileId": "default", "tabIds": ["tab-1"], "frame": null,
            "incognito": false, "sidebarOpen": true, "fullScreen": 1795624452665u64, "display": "UUID"
        }))
        .unwrap();
        assert_eq!(native.kind, WindowKind::Main);
        assert!(native.is_full_screen());
        assert_eq!(native.frame, None);
        assert!(native.extra.contains_key("sidebarOpen"));
        let out = serde_json::to_value(&webui).unwrap();
        assert_eq!(out["kind"], json!("main"));
        assert_eq!(out["frame"], json!([0, 90, 1512, 859]));
        assert!(out.get("maximized").is_none());
    }

    #[test]
    fn window_rows_need_ids_tab_lists_and_string_actives() {
        assert!(BrowserWindow::row_is_valid(
            &json!({"id": "w", "profileId": "p", "tabIds": [], "activeTabIds": {}})
        ));
        assert!(!BrowserWindow::row_is_valid(
            &json!({"id": "w", "profileId": "p", "tabIds": [1], "activeTabIds": {}})
        ));
        assert!(!BrowserWindow::row_is_valid(
            &json!({"id": "w", "profileId": "p", "tabIds": [], "activeTabIds": {"p": 3}})
        ));
        assert!(!BrowserWindow::row_is_valid(
            &json!({"id": "w", "profileId": "p", "tabIds": []})
        ));
    }

    #[test]
    fn toasts_queue_is_bounded() {
        let mut w = BrowserWindow::new(
            WindowId::new("w"),
            WindowKind::Main,
            ProfileId::default_profile(),
            0,
        );
        for id in 0..5 {
            w.push_toast(Toast {
                id,
                kind: ToastKind::Info,
                message: format!("{id}"),
                action: None,
                icon: None,
                created_at: 0,
                expires_at: None,
            });
        }
        assert_eq!(
            w.chrome.toasts.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![2, 3, 4]
        );
        assert!(WindowKind::Main.is_saved() && !WindowKind::LittleArdia.is_saved());
        assert_eq!(WindowKind::Incognito.key(), "private");
    }

    #[test]
    fn a_toast_waiting_for_an_answer_outlasts_passing_ones() {
        let mut w = BrowserWindow::new(
            WindowId::new("w"),
            WindowKind::Main,
            ProfileId::default_profile(),
            0,
        );
        let toast = |id: u64, expires_at: Option<i64>| Toast {
            id,
            kind: ToastKind::Info,
            message: format!("{id}"),
            action: None,
            icon: None,
            created_at: id as i64,
            expires_at,
        };
        w.push_toast(toast(1, None));
        for id in 2..8 {
            w.push_toast(toast(id, Some(id as i64 + 2_600)));
        }
        assert_eq!(
            w.chrome.toasts.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![1, 6, 7]
        );
    }

    #[test]
    fn a_new_timed_toast_shows_even_when_every_shown_toast_waits_for_an_answer() {
        let mut w = BrowserWindow::new(
            WindowId::new("w"),
            WindowKind::Main,
            ProfileId::default_profile(),
            0,
        );
        let toast = |id: u64, expires_at: Option<i64>| Toast {
            id,
            kind: ToastKind::Info,
            message: format!("{id}"),
            action: None,
            icon: None,
            created_at: id as i64,
            expires_at,
        };
        for id in 1..4 {
            w.push_toast(toast(id, None));
        }
        w.push_toast(toast(4, Some(4_000)));
        assert_eq!(
            w.chrome.toasts.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![2, 3, 4]
        );
    }

    #[test]
    fn a_toast_like_one_already_shown_replaces_it_at_the_end() {
        let mut w = BrowserWindow::new(
            WindowId::new("w"),
            WindowKind::Main,
            ProfileId::default_profile(),
            0,
        );
        let toast = |id: u64, message: &str, action: Option<&str>| Toast {
            id,
            kind: ToastKind::Info,
            message: message.into(),
            action: action.map(str::to_owned),
            icon: Some("checkmark.circle.fill".into()),
            created_at: id as i64,
            expires_at: Some(id as i64 + 2_600),
        };
        w.push_toast(toast(1, "Copied Current URL", None));
        w.push_toast(toast(2, "New Tab Created", Some("showNewTab:a")));
        w.push_toast(toast(3, "Copied Current URL", None));
        assert_eq!(
            w.chrome.toasts.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![2, 3],
            "copying again leaves one Copied toast, the newest, with a fresh timer"
        );
        w.push_toast(toast(4, "New Tab Created", Some("showNewTab:b")));
        assert_eq!(
            w.chrome
                .toasts
                .iter()
                .map(|t| (t.id, t.action.clone()))
                .collect::<Vec<_>>(),
            vec![(3, None), (4, Some("showNewTab:b".into()))],
            "a second tab opened behind points the one New Tab toast at the newer tab"
        );
        w.push_toast(toast(5, "Copied 2 Links", None));
        assert_eq!(w.chrome.toasts.len(), 3);
        w.push_toast(toast(6, "Tidied 4 tabs", Some("undoTidy:a")));
        w.push_toast(toast(7, "Tidied 4 tabs", Some("undoTidy:b")));
        assert_eq!(
            w.chrome.toasts.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![5, 6, 7],
            "two undos of different tidies both stay, so the older one can still be undone"
        );
    }

    #[test]
    fn a_newer_undo_clear_toast_replaces_the_older_whatever_it_says() {
        let mut w = BrowserWindow::new(
            WindowId::new("w"),
            WindowKind::Main,
            ProfileId::default_profile(),
            0,
        );
        let toast = |id: u64, message: &str, icon: Option<&str>| Toast {
            id,
            kind: ToastKind::Undo,
            message: message.into(),
            action: Some(UNDO_CLEAR_TOAST_ACTION.into()),
            icon: icon.map(str::to_owned),
            created_at: id as i64,
            expires_at: Some(id as i64 + 4_000),
        };
        w.push_toast(toast(1, "Cleared 2 Tabs", None));
        w.push_toast(toast(2, "Cleared 1 Tab", None));
        assert_eq!(
            w.chrome.toasts.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![2],
            "Undo restores only the latest batch, so only the latest clear keeps an Undo"
        );
        w.push_toast(toast(3, "Removed Pin", Some("pin.slash")));
        w.push_toast(toast(
            4,
            "Closed 2 Duplicate Tabs",
            Some("square.on.square"),
        ));
        assert_eq!(
            w.chrome.toasts.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![4]
        );
    }

    #[test]
    fn a_toast_pushed_again_under_its_id_updates_where_it_is() {
        let mut w = BrowserWindow::new(
            WindowId::new("w"),
            WindowKind::Main,
            ProfileId::default_profile(),
            0,
        );
        let toast = |id: u64, message: &str, at: i64| Toast {
            id,
            kind: ToastKind::Info,
            message: message.into(),
            action: None,
            icon: None,
            created_at: at,
            expires_at: None,
        };
        w.push_toast(toast(9, "Translating to English…\n10%", 100));
        w.push_toast(toast(1, "Copied Current URL", 200));
        w.push_toast(toast(9, "Translating to English…\n40%", 900));
        assert_eq!(
            w.chrome
                .toasts
                .iter()
                .map(|t| (t.id, t.message.clone()))
                .collect::<Vec<_>>(),
            vec![
                (9, "Translating to English…\n40%".to_owned()),
                (1, "Copied Current URL".to_owned())
            ],
            "progress updates in place instead of jumping to the bottom"
        );
        assert_eq!(
            w.chrome.toasts[0].created_at, 100,
            "an update doesn't fade the toast in again"
        );
    }

    #[test]
    fn a_toast_updated_into_the_twin_of_another_replaces_that_twin() {
        let mut w = BrowserWindow::new(
            WindowId::new("w"),
            WindowKind::Main,
            ProfileId::default_profile(),
            0,
        );
        let toast = |id: u64, message: &str, at: i64| Toast {
            id,
            kind: ToastKind::Info,
            message: message.into(),
            action: Some("copyQuoteLink:t".into()),
            icon: None,
            created_at: at,
            expires_at: None,
        };
        w.push_toast(toast(1, "Copied\nOffer", 100));
        w.push_toast(toast(2, "Copied", 200));
        w.push_toast(toast(2, "Copied\nOffer", 300));
        assert_eq!(
            w.chrome
                .toasts
                .iter()
                .map(|t| (t.id, t.created_at))
                .collect::<Vec<_>>(),
            vec![(2, 200)]
        );
    }
}
