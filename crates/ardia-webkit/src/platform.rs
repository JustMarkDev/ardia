#[path = "content_rules/platform.rs"]
pub(crate) mod content_rules;
#[path = "downloads/platform.rs"]
pub(crate) mod downloads;
#[path = "dropdown.rs"]
pub mod dropdown;
#[path = "file_panel.rs"]
pub mod file_panel;
#[path = "host/platform.rs"]
pub(crate) mod host;
#[path = "link_menu.rs"]
pub mod link_menu;
#[path = "platform/locale.rs"]
pub(crate) mod locale;
#[path = "media/platform.rs"]
pub(crate) mod media;
#[path = "notification_hub.rs"]
pub mod notification_hub;
#[path = "notification_workers/platform.rs"]
pub(crate) mod notification_workers;
#[path = "page_file/platform.rs"]
pub(crate) mod page_file;
#[path = "platform/passkeys.rs"]
pub(crate) mod passkeys;
#[path = "services/platform.rs"]
pub(crate) mod services;
#[path = "site_settings.rs"]
pub mod site_settings;
#[path = "site_sync/platform.rs"]
pub(crate) mod site_sync;

pub(crate) fn schedule_orphan_sweep(_has_drained: bool) {}

pub(crate) mod exports {
    pub use super::{dropdown, file_panel, link_menu, notification_hub, site_settings};
}
