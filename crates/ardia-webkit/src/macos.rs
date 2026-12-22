pub mod media {
    mod focus;
    #[path = "macos.rs"]
    pub mod sight;
    pub use focus::back_on_tab;
}

#[path = "content_rules/macos.rs"]
pub(crate) mod content_rules;
#[path = "downloads/macos.rs"]
pub(crate) mod downloads;
#[path = "file_panel/macos.rs"]
pub mod file_panel;
#[path = "link_menu/macos.rs"]
pub mod link_menu;
#[path = "site_settings/macos.rs"]
pub mod site_settings;
pub mod dropdown {
    mod macos;
    #[path = "../dropdown.rs"]
    mod shared;

    pub use macos::{Handlers, close, is_shown, move_selection, selected_row, show};
    pub use shared::*;
}
#[path = "host/macos.rs"]
pub(crate) mod host;
#[path = "macos/locale.rs"]
pub(crate) mod locale;
#[cfg(test)]
#[path = "native_audit.rs"]
pub(crate) mod native_audit;
pub mod notification_hub {
    mod macos;
    #[path = "../notification_hub.rs"]
    mod shared;

    pub use macos::{
        activate_on_click, cancel_waiting, install_hub, post_rich, post_rich_reporting,
        withdraw_waiting,
    };
    pub use shared::*;
}
#[path = "notification_workers/macos.rs"]
pub(crate) mod notification_workers;
#[path = "page_file/macos/mod.rs"]
pub(crate) mod page_file;
#[path = "macos/passkeys.rs"]
pub(crate) mod passkeys;
#[path = "plugin_scripts.rs"]
pub mod plugin_scripts;
#[path = "services/macos.rs"]
pub(crate) mod services;
#[path = "site_sync/macos.rs"]
pub(crate) mod site_sync;

pub(crate) fn schedule_orphan_sweep(has_drained: bool) {
    if has_drained {
        crate::counted::main_queue::later_under(
            crate::counted::token(),
            std::time::Duration::ZERO,
            crate::retiring::release_orphans_here,
        );
    }
}

pub(crate) mod exports {
    pub use super::{
        dropdown, file_panel, link_menu, notification_hub, plugin_scripts, site_settings,
    };
}

pub mod context_menu {
    mod builder;
    pub(crate) mod mac;
    mod video_frame;
    pub use video_frame::*;

    include!("context_menu.rs");
}

pub mod page {
    mod first_load;
    mod picture_queue;
    #[path = "macos/mod.rs"]
    mod platform;

    include!("page/mod.rs");
}

pub mod site_data {
    mod cookies;
    mod drm_storage;
    mod ledger;
    mod merge;
    pub mod native;
    #[path = "macos.rs"]
    mod platform;
    mod storage;
    mod writes;
    pub use storage::*;

    include!("site_data.rs");
}
