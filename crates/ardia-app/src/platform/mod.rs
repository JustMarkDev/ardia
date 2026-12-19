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
#[path = "../library_actions/dialogs/platform.rs"]
pub(crate) mod dialogs;
#[path = "../full_screen_menu_bar/platform.rs"]
pub(crate) mod full_screen_menu_bar;
#[path = "../hidden_pages/stub.rs"]
mod hidden_pages;
#[path = "../layout_write_counts/platform.rs"]
pub(crate) mod layout_write_counts;
#[path = "../link_sources/platform.rs"]
pub(crate) mod link_sources;
#[path = "../content_blocker/menu_pick/platform.rs"]
pub(crate) mod menu_pick;
#[path = "../mouse_shortcuts/platform.rs"]
pub(crate) mod mouse_shortcuts;
#[path = "../control_ops/offscreen/host.rs"]
pub(crate) mod offscreen;
#[path = "../page_swipe/platform.rs"]
pub(crate) mod page_swipe;
#[path = "../page_window_drag/platform.rs"]
pub(crate) mod page_window_drag;
#[path = "../peek_links/platform.rs"]
pub(crate) mod peek_links;
#[cfg(unix)]
#[path = "../plugins/v3/host/process/posix.rs"]
pub(crate) mod plugin_process;
#[path = "../private_pasteboard/platform.rs"]
pub(crate) mod private_pasteboard;
#[cfg(unix)]
#[path = "../plugins/after_update/os/group.rs"]
pub(crate) mod process_group;
#[path = "../profiling/platform.rs"]
pub(crate) mod profiling;
#[path = "../screen_capture/platform.rs"]
pub(crate) mod screen_capture;
#[path = "../scroll_phase/platform.rs"]
pub(crate) mod scroll_phase;
#[path = "../updater/staged_copies/plist.rs"]
pub(crate) mod staged_copies;
#[path = "../system_contrast/platform.rs"]
pub(crate) mod system_contrast;
#[path = "../system_setup/platform.rs"]
pub(crate) mod system_setup;
#[path = "../telemetry/platform.rs"]
pub(crate) mod telemetry;
#[path = "../undo_reopen/platform.rs"]
pub(crate) mod undo_reopen;
#[path = "../window_present/platform.rs"]
pub(crate) mod window_present;

pub(crate) use backend::*;
