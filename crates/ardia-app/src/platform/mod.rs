#[cfg(not(kani))]
#[path = "../acted_full_screen/platform.rs"]
pub(crate) mod acted_full_screen;
#[cfg(test)]
#[path = "../app_icon_theme/active.rs"]
pub(crate) mod active_icon_theme;
#[path = "../adopt/platform/desktop.rs"]
pub(crate) mod adopt;
#[path = "../app_commands/platform.rs"]
pub(crate) mod app_commands;
#[path = "../app_icons/platform.rs"]
pub(crate) mod app_icons;
#[cfg(test)]
#[path = "../little_handoff/app_links.rs"]
mod app_links;
#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod backend;
#[path = "../boot/platform.rs"]
pub(crate) mod boot;
#[path = "../import_run/platform/browser.rs"]
pub(crate) mod browser_import;
#[path = "../system_probe/browser.rs"]
pub(crate) mod browser_settings;
#[cfg(test)]
#[path = "../updater/tests/build_tests.rs"]
mod build_tests;
#[path = "../bundle_icon/platform.rs"]
pub(crate) mod bundle_icon;
#[path = "../calendar/platform.rs"]
pub(crate) mod calendar;
#[path = "../capture/platform.rs"]
pub(crate) mod capture;
#[path = "../child_cpu/stub.rs"]
pub(crate) mod child_cpu_stub;
#[path = "../close_warnings/platform.rs"]
pub(crate) mod close_warnings;
#[path = "../context_menu_share/platform.rs"]
pub(crate) mod context_menu_share;
#[path = "../control_signals/platform.rs"]
pub(crate) mod control_signals;
#[path = "../import_readers/dia_tabs.rs"]
pub mod dia_tabs;
#[path = "../library_actions/dialogs/platform.rs"]
pub(crate) mod dialogs;
#[path = "../control_doorbell/prompt.rs"]
pub(crate) mod doorbell_prompt;
#[path = "../shared_folders/sharing.rs"]
pub(crate) mod folder_sharing;
#[path = "../folder_watch/mod.rs"]
pub mod folder_watch;
#[path = "../full_screen_menu_bar/platform.rs"]
pub(crate) mod full_screen_menu_bar;
#[cfg(test)]
#[path = "../mouse_gestures/dispatch.rs"]
mod gesture_dispatch;
#[path = "../global_hotkey/platform.rs"]
pub(crate) mod global_hotkey;
#[cfg(test)]
#[path = "../global_hotkey/shortcut.rs"]
mod global_shortcut;
#[path = "../gpu_access/platform.rs"]
pub(crate) mod gpu_access;
#[path = "../host_window/gpui.rs"]
pub(crate) mod gpui_window;
#[path = "../hidden_pages/stub.rs"]
pub mod hidden_pages;
#[cfg_attr(windows, path = "../host_window/windows.rs")]
#[cfg_attr(not(windows), path = "../host_window/backend.rs")]
pub(crate) mod host_window;
#[path = "../intro_music/platform.rs"]
pub(crate) mod intro_music;
#[path = "../layout_write_counts/platform.rs"]
pub(crate) mod layout_write_counts;
#[cfg(test)]
#[path = "../layout_write_counts/fields.rs"]
pub(crate) mod layout_write_counts_fields;
#[path = "../link_activation/platform.rs"]
pub(crate) mod link_activation;
#[path = "../link_sources/platform.rs"]
pub(crate) mod link_sources;
#[path = "../main_thread.rs"]
pub mod main_thread;
#[path = "../meadow/mod.rs"]
pub mod meadow;
#[path = "../control_ops/menus/catalog.rs"]
pub mod menu_catalog;
#[path = "../content_blocker/menu_pick/platform.rs"]
pub(crate) mod menu_pick;
#[path = "../menu_swatch.rs"]
pub mod menu_swatch;
#[path = "../mouse_gestures/platform.rs"]
pub(crate) mod mouse_gestures;
#[path = "../mouse_shortcuts/platform.rs"]
pub(crate) mod mouse_shortcuts;
#[path = "../menu_bridge/native.rs"]
pub mod native_menu;
#[path = "../native_ui/shell/platform.rs"]
pub(crate) mod native_shell;
#[path = "../native_ui/platform.rs"]
pub(crate) mod native_ui;
#[path = "../control_ops/offscreen/host.rs"]
pub(crate) mod offscreen;
#[path = "../page_swipe/platform.rs"]
pub(crate) mod page_swipe;
#[path = "../page_window_drag/platform.rs"]
pub(crate) mod page_window_drag;
#[cfg(test)]
#[path = "../path_picker/desktop_tests.rs"]
mod path_picker_tests;
#[path = "../peek_links/platform.rs"]
pub(crate) mod peek_links;
#[path = "../content_blocker/pick/platform.rs"]
pub(crate) mod pick_observer;
#[path = "../pip_activation/platform.rs"]
pub(crate) mod pip_activation;
#[path = "../plugins/v3/ui/file_dialog/platform.rs"]
pub(crate) mod plugin_dialog;
#[cfg(unix)]
#[path = "../plugins/v3/host/process/posix.rs"]
pub(crate) mod plugin_process;
#[cfg_attr(windows, path = "../pointer/windows.rs")]
#[cfg_attr(not(windows), path = "../pointer/desktop.rs")]
pub(crate) mod pointer_hook;
#[path = "../policy.rs"]
pub mod policy;
#[path = "../private_pasteboard/platform.rs"]
pub(crate) mod private_pasteboard;
#[cfg(unix)]
#[path = "../plugins/after_update/os/group.rs"]
pub(crate) mod process_group;
#[path = "../profiling/platform.rs"]
pub(crate) mod profiling;
#[path = "../recorder/platform.rs"]
pub(crate) mod recorder;
#[path = "../sync_engine/recovery_kit/platform.rs"]
pub(crate) mod recovery_kit;
#[cfg(all(test, unix))]
#[path = "../relaunch/bundle.rs"]
pub(crate) mod relaunch_bundle;
#[path = "../screen_capture/platform.rs"]
pub(crate) mod screen_capture;
#[path = "../scripting.rs"]
pub mod scripting;
#[path = "../scroll_bars/platform.rs"]
pub(crate) mod scroll_bars;
#[path = "../scroll_phase/platform.rs"]
pub(crate) mod scroll_phase;
#[cfg(test)]
#[path = "../scroll_phase/cancel.rs"]
pub(crate) mod scroll_phase_cancel;
#[path = "../scroll_zoom/platform.rs"]
pub(crate) mod scroll_zoom;
#[cfg(test)]
#[path = "../scroll_zoom/device_kinds/mod.rs"]
pub(crate) mod scroll_zoom_device_kinds;
#[path = "../sidebar_edge/platform.rs"]
pub(crate) mod sidebar_edge;
#[cfg(unix)]
#[path = "../ipc/unix/platform.rs"]
pub(crate) mod socket_access;
#[path = "../updater/staged_copies/plist.rs"]
pub(crate) mod staged_copies;
#[path = "../symbols/platform.rs"]
pub(crate) mod symbols;
#[path = "../sync_engine/actions/platform/mod.rs"]
pub mod sync_actions;
#[path = "../synthetic_input/platform.rs"]
pub(crate) mod synthetic_input;
#[cfg(test)]
#[path = "../synthetic_input/characters.rs"]
pub(crate) mod synthetic_input_characters;
#[path = "../system_contrast/platform.rs"]
pub(crate) mod system_contrast;
#[path = "../telemetry_events/platform/native.rs"]
pub(crate) mod system_metrics;
#[path = "../system_permissions/platform.rs"]
pub(crate) mod system_permissions;
#[path = "../system_setup/platform.rs"]
pub(crate) mod system_setup;
#[path = "../telemetry/platform.rs"]
pub(crate) mod telemetry;
#[path = "../text_services/platform.rs"]
pub(crate) mod text_services;
#[path = "../dev_hot_tokens/platform.rs"]
pub(crate) mod token_watcher;
#[path = "../undo_reopen/platform.rs"]
pub(crate) mod undo_reopen;
#[cfg(test)]
#[path = "../screen_share/webkit_capture.rs"]
mod webkit_capture;
#[path = "../webkit/host/platform.rs"]
pub(crate) mod webkit_host;
#[cfg(any(not(windows), test))]
#[path = "../host_window/corners.rs"]
pub(crate) mod window_corners;
#[path = "../window_frames/platform.rs"]
pub(crate) mod window_frames;
#[path = "../window_present/platform.rs"]
pub(crate) mod window_present;
#[path = "../window_roles.rs"]
pub mod window_roles;

#[path = "../webkit/suggestions.rs"]
pub(crate) mod suggestions;

pub(crate) mod webkit {
    pub(crate) use super::suggestions;
    pub use ardia_webkit::dropdown;
}

pub(crate) use backend::*;
pub use backend::{os_secrets, updater};

pub(crate) fn gpui_window_handle(window: &gpui::Window) -> ardia_platform::HostWindowHandle {
    ardia_platform::HostWindowHandle::from_raw(window.window_handle().window_id().as_u64() as usize)
}

pub(crate) fn observe_screen_lock(_locked: impl Fn() + 'static) {}

#[cfg(unix)]
pub(crate) fn set_address_length(_: &mut libc::sockaddr_un, _: libc::socklen_t) {}

pub(crate) use crate::control_ops::targets::timer as question_poll;

pub(crate) fn decode_thumbnail_bgra(
    _: &[u8],
    _: crate::tab_pictures::PictureFit,
) -> Option<image::RgbaImage> {
    None
}

pub mod dev_hot_tokens {
    pub use crate::dev_hot_tokens_shared::*;
}

pub mod shell {
    pub use super::native_shell::open_link;
    pub use crate::native_ui::shell_shared::*;
}

pub mod spawn {
    pub use crate::spawn_shared::*;
}

#[path = "../app_icon_choice"]
pub mod app_icon_choice {
    #[path = "platform.rs"]
    mod platform;

    include!("../app_icon_choice/mod.rs");
}

#[path = "../power_up"]
pub mod power_up {
    #[path = "platform.rs"]
    mod platform;

    include!("../power_up/mod.rs");
}

#[path = "../coordinator/platform/mod.rs"]
pub(crate) mod coordinator_platform;

#[path = "../shell"]
pub mod app_shell {
    #[path = "platform.rs"]
    mod platform;

    include!("../shell/mod.rs");
}

#[cfg(test)]
#[path = "../import_readers/adversarial_tests.rs"]
mod adversarial_tests;

#[cfg(unix)]
#[path = "../native_messaging"]
pub mod messaging {
    pub(crate) mod stamp {
        #[cfg(test)]
        pub(crate) mod warm;

        include!("../native_messaging/stamp.rs");
    }
    #[cfg(test)]
    mod tests;

    include!("../native_messaging/mod.rs");
}

#[path = "../file_arms/mod.rs"]
pub mod file_arms;

#[path = "../sync_engine/folder_watch.rs"]
pub(crate) mod sync_folder_watch;
