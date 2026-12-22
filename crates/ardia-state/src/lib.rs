#![cfg_attr(not(test), forbid(unsafe_code))]

mod macros;

pub mod actions;
pub mod adaptive_dark;
pub mod agent_forks;
pub mod air_traffic;
pub mod arrangement;
pub mod auto_clean_up;
pub mod automation_rules;
pub mod bookmarks;
pub mod clean_up;
pub mod closed;
pub mod commands;
pub mod control_scope;
pub mod ctrl_tab_keys;
pub mod docks;
pub mod downloads;
pub mod duplicate_tabs;
pub mod engines;
pub mod extension_rules;
pub mod group_carry;
pub mod group_names;
pub mod group_panel;
pub mod group_unload;
pub mod groups;
pub mod history;
pub use ardia_omnibox::host_idn;
pub mod ids;
pub mod import;
pub mod json;
pub mod link_routing;
pub mod live;
pub mod model;
pub mod mute;
pub mod new_tab_extensions;
pub mod new_tab_home;
pub mod ntp_extras;
pub use ardia_omnibox as omnibox;
pub mod persistence;
pub mod pin_handoff;
pub mod pin_share;
pub mod pin_tables;
pub mod platform;
pub mod platform_copy;
pub mod plist;
pub mod plugin_pages;
pub mod profile_circles;
pub mod profiles;
pub mod saved_layout;
pub mod settings;
pub mod settled;
pub mod shared_folders;
pub mod shared_hosts;
mod shortcut_search;
pub mod shortcuts;
pub mod shown_tabs;
pub mod split_origins;
pub mod splits;
pub mod state;
pub mod store;
pub mod strip_mode;
pub mod sync;
pub mod sync_api;
pub use ardia_sync_merge as sync_engine;
pub mod sync_writes;
pub mod tab_map;
pub mod tab_share;
pub mod tab_use;
pub mod tabs;
pub mod telemetry_hooks;
pub mod text_fragment;
pub mod tidy;
pub mod tile_letters;
pub mod unread;
pub mod window_fit;
pub mod windows;
pub mod zoom;

pub use actions::{
    Action, ActionError, ChangeSet, GroupPatch, NewTab, Outcome, PageUpdate, ProfilePatch, Topics,
};
pub use ids::{
    BookmarkId, ContainerId, DownloadId, EntryId, GroupId, IdGen, ProfileId, RuleId, SplitId,
    TabId, WindowId,
};
pub use model::Millis;
pub use persistence::{DataDir, PersistError};
pub use state::BrowserState;
pub use store::{BrowserStore, Interest, Subscription, Update, UpdateStamp};

#[cfg(kani)]
mod proofs;
