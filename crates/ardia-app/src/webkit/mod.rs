pub(crate) mod host;
pub use crate::platform::webkit::*;
pub use ardia_webkit::{
    WebKitEvent, WebKitNavigation, WebKitSink, ZOOM_LEVELS, answer, certs, content_rules,
    downloads, file_panel, next_zoom, notification_hub, notification_workers, page_file, page_text,
    site_gate,
};
pub(crate) use host::{post_plugin_frame, post_plugin_scripts};

pub mod autofill;
pub mod context_menu;
pub mod link_menu;
pub mod logins;
pub mod media;
pub mod notifications;
pub mod page;
pub mod page_events;
pub mod passkeys;
pub mod permissions;
pub mod retiring;
pub mod services;
pub mod site_answers;
pub mod site_data;
pub mod site_settings;
pub mod site_sync;
pub mod swap;
pub mod tabs;
pub mod telemetry;
mod visits;
