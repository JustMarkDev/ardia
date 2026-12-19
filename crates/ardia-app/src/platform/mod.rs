#[path = "../app_commands/platform.rs"]
pub(crate) mod app_commands;
#[path = "../app_icons/platform.rs"]
pub(crate) mod app_icons;
#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod backend;
#[path = "../capture/platform.rs"]
pub(crate) mod capture;
#[path = "../child_cpu/stub.rs"]
pub(crate) mod child_cpu_stub;
#[path = "../dev_hot_tokens/platform.rs"]
pub(crate) mod dev_hot_tokens;
#[path = "../layout_write_counts/platform.rs"]
pub(crate) mod layout_write_counts;
#[path = "../link_sources/platform.rs"]
pub(crate) mod link_sources;
#[path = "../mouse_shortcuts/platform.rs"]
pub(crate) mod mouse_shortcuts;
#[path = "../peek_links/platform.rs"]
pub(crate) mod peek_links;
#[cfg(unix)]
#[path = "../plugins/after_update/os/group.rs"]
pub(crate) mod process_group;
#[path = "../profiling/platform.rs"]
pub(crate) mod profiling;
#[path = "../system_setup/platform.rs"]
pub(crate) mod system_setup;
#[path = "../telemetry/platform.rs"]
pub(crate) mod telemetry;
#[path = "../undo_reopen/platform.rs"]
pub(crate) mod undo_reopen;
#[path = "../window_present/platform.rs"]
pub(crate) mod window_present;

pub(crate) use backend::*;
