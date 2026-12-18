mod host;
pub(crate) use host::{post_plugin_frame, post_plugin_scripts};
#[cfg_attr(target_os = "macos", path = "suggestions/macos.rs")]
#[cfg_attr(not(target_os = "macos"), path = "suggestions/stub.rs")]
mod suggestions;

#[cfg(target_os = "macos")]
pub use ardia_webkit::plugin_scripts;
pub use ardia_webkit::{
    WebKitEvent, WebKitNavigation, WebKitSink, ZOOM_LEVELS, answer, certs, content_rules,
    downloads, dropdown, file_panel, next_zoom, notification_hub, notification_workers, page_file,
    page_text, site_gate,
};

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
