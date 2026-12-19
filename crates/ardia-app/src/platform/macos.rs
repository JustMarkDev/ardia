#[path = "../secrets/macos.rs"]
pub(crate) mod account_secrets;
#[cfg(not(kani))]
#[path = "../acted_full_screen/macos.rs"]
pub(crate) mod acted_full_screen;
#[path = "../adopt/platform/macos.rs"]
pub(crate) mod adopt;
#[path = "../app_commands/macos.rs"]
pub(crate) mod app_commands;
#[path = "../app_icons/macos.rs"]
pub(crate) mod app_icons;
#[path = "../little_handoff/app_links.rs"]
mod app_links;
#[cfg(test)]
#[path = "avif_tests.rs"]
mod avif_tests;
#[path = "../bundle_icon/macos.rs"]
pub(crate) mod bundle_icon;
#[path = "../calendar/macos.rs"]
pub(crate) mod calendar;
#[path = "../capture/macos.rs"]
pub(crate) mod capture;
#[cfg(test)]
#[path = "../child_cpu/counters.rs"]
pub(crate) mod child_counters;
#[path = "../child_cpu/macos.rs"]
pub(crate) mod child_cpu;
#[path = "../import_readers/chromium_secrets/macos.rs"]
pub(crate) mod chromium_secrets;
#[path = "../cli/macos.rs"]
pub(crate) mod cli;
#[path = "../close_warnings/macos.rs"]
pub(crate) mod close_warnings;
#[path = "../context_menu_share/macos.rs"]
pub(crate) mod context_menu_share;
#[path = "../control_peer/macos.rs"]
pub(crate) mod control_peer;
#[path = "../control_signals/macos.rs"]
pub(crate) mod control_signals;
#[cfg(test)]
#[path = "../system_contrast/desktop.rs"]
mod desktop_contrast;
#[path = "../dev_hot_tokens/macos.rs"]
pub(crate) mod dev_hot_tokens;
#[path = "../import_readers/dia_tabs/macos.rs"]
pub(crate) mod dia_tabs;
#[path = "../library_actions/dialogs/macos.rs"]
pub(crate) mod dialogs;
#[path = "../control_doorbell/macos.rs"]
pub(crate) mod doorbell_prompt;
#[path = "../library_actions/unix/macos.rs"]
pub(crate) mod file_rename;
#[path = "../full_screen_menu_bar/macos.rs"]
pub(crate) mod full_screen_menu_bar;
#[path = "../mouse_gestures/dispatch.rs"]
mod gesture_dispatch;
#[path = "../global_hotkey/macos.rs"]
pub(crate) mod global_hotkey;
#[path = "../global_hotkey/shortcut.rs"]
mod global_shortcut;
#[path = "../gpu_access/macos.rs"]
pub(crate) mod gpu_access;
#[cfg(test)]
#[path = "../host_window/gpui.rs"]
pub(crate) mod gpui_window;
#[path = "../host_window/macos.rs"]
pub(crate) mod host_window;
#[path = "../hosted_desktop/platform.rs"]
pub(crate) mod hosted_desktop;
#[path = "../intro_music/macos.rs"]
pub(crate) mod intro_music;
#[path = "../ipc/platform/launch.rs"]
pub(crate) mod ipc_launch;
#[path = "../layout_write_counts/macos.rs"]
pub(crate) mod layout_write_counts;
#[path = "../layout_write_counts/fields.rs"]
pub(crate) mod layout_write_counts_fields;
#[cfg(test)]
#[path = "../plugins/os_fs/lease_tests.rs"]
mod lease_tests;
#[path = "../link_sources/macos.rs"]
pub(crate) mod link_sources;
#[cfg(test)]
#[path = "../system_probe/linux_login.rs"]
pub(crate) mod linux_login;
#[path = "../little_handoff/macos.rs"]
pub(crate) mod little_handoff;
#[path = "../meadow/macos.rs"]
pub mod meadow;
#[path = "../control_ops/menus/macos.rs"]
pub mod menu_catalog;
#[path = "../content_blocker/menu_pick/macos.rs"]
pub(crate) mod menu_pick;
#[path = "../mouse_shortcuts/macos.rs"]
pub(crate) mod mouse_shortcuts;
#[path = "../native_messaging/macos.rs"]
pub(crate) mod native_messaging;
#[path = "../native_ui/shell/macos.rs"]
pub(crate) mod native_shell;
#[path = "../native_ui/macos.rs"]
pub(crate) mod native_ui;
#[path = "../notifications/macos.rs"]
pub(crate) mod notifications;
#[path = "../control_ops/offscreen/macos.rs"]
pub(crate) mod offscreen;
#[path = "../page_swipe/macos.rs"]
pub(crate) mod page_swipe;
#[path = "../page_window_drag/macos.rs"]
pub(crate) mod page_window_drag;
#[path = "../peek_links/macos.rs"]
pub(crate) mod peek_links;
#[path = "../pip_activation/macos.rs"]
pub(crate) mod pip_activation;
#[path = "../plugins/os_fs/macos.rs"]
pub(crate) mod plugin_fs;
#[path = "../plugins/v3/host/process/macos.rs"]
pub(crate) mod plugin_process;
#[path = "../plugins/secrets/macos.rs"]
pub(crate) mod plugin_secrets;
#[path = "../popup_host/macos.rs"]
mod popup_host;
#[path = "../premain/macos.rs"]
pub(crate) mod premain;
#[path = "../private_pasteboard/macos.rs"]
pub(crate) mod private_pasteboard;
#[path = "../plugins/v3/inspector/proc_stats/macos.rs"]
pub(crate) mod proc_stats;
#[cfg(test)]
#[path = "../plugins/v3/inspector/proc_stats/live_tests.rs"]
mod proc_stats_tests;
#[path = "../plugins/after_update/os/macos.rs"]
pub(crate) mod process_group;
#[path = "../profiling/macos.rs"]
pub(crate) mod profiling;
#[path = "../plugins/programs/os/macos.rs"]
pub(crate) mod program_layout;
#[path = "../sync_engine/recovery_kit/macos.rs"]
pub(crate) mod recovery_kit;
#[path = "../plugins/v3/safe_mode/macos.rs"]
pub(crate) mod safe_mode;
#[path = "../screen_capture/macos.rs"]
pub(crate) mod screen_capture;
#[path = "../scroll_bars/macos.rs"]
pub(crate) mod scroll_bars;
#[path = "../scroll_phase/macos/mod.rs"]
pub(crate) mod scroll_phase;
#[path = "../scroll_phase/cancel.rs"]
pub(crate) mod scroll_phase_cancel;
#[path = "../scroll_zoom/macos.rs"]
pub(crate) mod scroll_zoom;
#[path = "../ipc/unix/macos.rs"]
pub(crate) mod socket_access;
#[path = "../updater/staged_copies/macos.rs"]
pub(crate) mod staged_copies;
#[path = "../symbols/macos.rs"]
pub(crate) mod symbols;
#[cfg(test)]
#[path = "../sync_engine/keys/adopting.rs"]
pub(crate) mod sync_key_adoption;
#[path = "../sync_engine/keys/macos.rs"]
pub(crate) mod sync_keys;
#[path = "../synthetic_input/characters.rs"]
pub(crate) mod synthetic_input_characters;
#[path = "../system_contrast/macos.rs"]
pub(crate) mod system_contrast;
#[path = "../system_permissions/macos.rs"]
pub(crate) mod system_permissions;
#[path = "../system_probe/macos.rs"]
pub(crate) mod system_probe;
#[path = "../system_setup/macos.rs"]
pub(crate) mod system_setup;
#[path = "../system_state/macos.rs"]
pub(crate) mod system_state;
#[path = "../tab_pictures/macos.rs"]
mod tab_pictures;
#[path = "../telemetry/macos.rs"]
pub(crate) mod telemetry;
#[path = "../text_services/macos.rs"]
pub(crate) mod text_services;
#[path = "../undo_reopen/macos.rs"]
pub(crate) mod undo_reopen;
#[cfg(test)]
#[path = "../premain/uptime.rs"]
pub(crate) mod uptime;
#[cfg(test)]
#[path = "../host_window/corners.rs"]
pub(crate) mod window_corners;
#[path = "../window_present/macos.rs"]
pub(crate) mod window_present;

#[path = "../webkit/suggestions/macos.rs"]
pub(crate) mod suggestions;

pub(crate) mod webkit {
    pub(crate) use super::suggestions;
    pub use ardia_webkit::{dropdown, plugin_scripts};
}

#[path = "../update_prewarm.rs"]
pub mod update_prewarm;

pub(crate) mod launch {
    pub use super::update_prewarm;
    pub use crate::boot::platform::*;
}

pub(crate) const DESKTOP_OS: Option<ardia_platform::OsKind> = Some(ardia_platform::OsKind::Mac);

pub(crate) fn observe_screen_lock(locked: impl Fn() + 'static) {
    use crate::note_center::{Center, Queue, observe_forever};
    let block =
        block2::RcBlock::new(move |_: std::ptr::NonNull<objc2::runtime::AnyObject>| locked());
    observe_forever(
        Center::Distributed,
        "com.apple.screenIsLocked",
        Queue::Main,
        &block,
    );
}

pub(crate) fn set_address_length(addr: &mut libc::sockaddr_un, len: libc::socklen_t) {
    addr.sun_len = len as u8;
}

pub(crate) fn question_poll(after: std::time::Duration) -> futures::channel::oneshot::Receiver<()> {
    let (done, wait) = futures::channel::oneshot::channel();
    crate::counted::main_queue::later_under(crate::counted::token(), after, move || {
        let _ = done.send(());
    });
    wait
}

pub(crate) use tab_pictures::decode_thumbnail_bgra;
