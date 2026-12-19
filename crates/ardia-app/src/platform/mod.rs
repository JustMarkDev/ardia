#[cfg(not(kani))]
#[path = "../acted_full_screen/platform.rs"]
pub(crate) mod acted_full_screen;
#[path = "../app_commands/platform.rs"]
pub(crate) mod app_commands;
#[path = "../app_icons/platform.rs"]
pub(crate) mod app_icons;
#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod backend;
#[path = "../bundle_icon/platform.rs"]
pub(crate) mod bundle_icon;
#[path = "../capture/platform.rs"]
pub(crate) mod capture;
#[path = "../child_cpu/stub.rs"]
pub(crate) mod child_cpu_stub;
#[path = "../context_menu_share/platform.rs"]
pub(crate) mod context_menu_share;
#[path = "../control_signals/platform.rs"]
pub(crate) mod control_signals;
#[path = "../dev_hot_tokens/platform.rs"]
pub(crate) mod dev_hot_tokens;
#[path = "../library_actions/dialogs/platform.rs"]
pub(crate) mod dialogs;
#[path = "../full_screen_menu_bar/platform.rs"]
pub(crate) mod full_screen_menu_bar;
#[path = "../host_window/gpui.rs"]
pub(crate) mod gpui_window;
#[path = "../hidden_pages/stub.rs"]
mod hidden_pages;
#[cfg_attr(windows, path = "../host_window/windows.rs")]
#[cfg_attr(not(windows), path = "../host_window/backend.rs")]
pub(crate) mod host_window;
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
#[path = "../pip_activation/platform.rs"]
pub(crate) mod pip_activation;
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
#[path = "../scroll_zoom/platform.rs"]
pub(crate) mod scroll_zoom;
#[path = "../updater/staged_copies/plist.rs"]
pub(crate) mod staged_copies;
#[path = "../system_contrast/platform.rs"]
pub(crate) mod system_contrast;
#[path = "../system_permissions/platform.rs"]
pub(crate) mod system_permissions;
#[path = "../system_setup/platform.rs"]
pub(crate) mod system_setup;
#[path = "../telemetry/platform.rs"]
pub(crate) mod telemetry;
#[path = "../undo_reopen/platform.rs"]
pub(crate) mod undo_reopen;
#[cfg(any(not(windows), test))]
#[path = "../host_window/corners.rs"]
pub(crate) mod window_corners;
#[path = "../window_present/platform.rs"]
pub(crate) mod window_present;

#[path = "../webkit/suggestions.rs"]
pub(crate) mod suggestions;

pub(crate) mod webkit {
    pub(crate) use super::suggestions;
    pub use ardia_webkit::dropdown;
}

pub(crate) use backend::*;

pub(crate) fn gpui_window_handle(window: &gpui::Window) -> ardia_platform::HostWindowHandle {
    ardia_platform::HostWindowHandle::from_raw(window.window_handle().window_id().as_u64() as usize)
}
