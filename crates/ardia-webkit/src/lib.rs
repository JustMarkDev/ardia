use std::sync::Arc;

use ardia_state::{TabId, control_scope};
use ardia_telemetry::counted;

pub mod answer;
pub mod autofill;
pub mod certs;
pub mod content_rules;
pub mod context_menu;
pub mod downloads;
pub use platform::dropdown;
pub mod file_panel;
pub mod host;
pub mod link_menu;
pub mod logins;
pub mod media;
pub mod notification;
pub use platform::notification_hub;
pub mod notification_workers;
pub mod page;
pub mod page_events;
pub mod page_file;
pub mod page_text;
pub mod passkeys;
pub mod permissions;
#[cfg_attr(target_os = "macos", path = "macos.rs")]
mod platform;
pub mod plugin_bridge;
#[cfg(target_os = "macos")]
pub mod plugin_scripts;
pub mod retiring;
pub mod services;
pub mod site_answers;
pub mod site_data;
pub mod site_gate;
pub mod site_settings;
pub mod site_sync;
pub mod telemetry;
pub mod url_match;

pub const ZOOM_LEVELS: [f64; 17] = [
    0.25,
    1.0 / 3.0,
    0.5,
    2.0 / 3.0,
    0.75,
    0.8,
    0.9,
    1.0,
    1.1,
    1.25,
    1.5,
    1.75,
    2.0,
    2.5,
    3.0,
    4.0,
    5.0,
];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WebKitNavigation {
    pub url: String,
    pub committed_url: String,
    pub title: String,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub loading: bool,
    pub theme_color: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum WebKitEvent {
    Navigation(WebKitNavigation),
    Progress(f64),
    Committed {
        url: String,
        finished_pending: bool,
    },
    PendingLoadEnded,
    Zoom(f64),
    Icons(Vec<String>),
    FindMatches(Option<u32>, u32),
    Page(page_events::PageEvent),
    Media {
        audible: bool,
    },
    Fullscreen(bool),
    ActivateForPictureInPicture {
        from_other_app: bool,
    },
    OpenPopup {
        held: String,
        url: String,
        background: bool,
    },
    OpenUrl {
        url: String,
        background: bool,
    },
    WindowClose,
    Crashed,
    ProtectedMedia {
        key_system: String,
    },
    Unsaved(bool),
    Message(services::PageMessage),
    Menu(context_menu::MenuCommand),
    UnclaimedEscape,
    PersonInput,
}

pub type WebKitSink = Arc<dyn Fn(TabId, WebKitEvent) + Send + Sync>;

pub fn next_zoom(current: f64, direction: i32) -> f64 {
    match direction.signum() {
        1 => ZOOM_LEVELS
            .iter()
            .copied()
            .find(|level| *level > current + 0.001)
            .unwrap_or(current),
        -1 => ZOOM_LEVELS
            .iter()
            .copied()
            .rev()
            .find(|level| *level < current - 0.001)
            .unwrap_or(current),
        _ => 1.0,
    }
}
