#[path = "../secrets/macos.rs"]
pub(crate) mod account_secrets;
#[cfg(test)]
#[path = "../ipc/unix/acl_tests.rs"]
mod acl_tests;
#[cfg(not(kani))]
#[path = "../acted_full_screen/macos.rs"]
pub(crate) mod acted_full_screen;
#[path = "../app_icon_theme/active.rs"]
pub(crate) mod active_icon_theme;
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
#[cfg(test)]
#[path = "../backdrop/tests/macos.rs"]
mod backdrop_tests;
#[path = "../boot/macos.rs"]
pub(crate) mod boot;
#[path = "../import_run/platform/macos.rs"]
pub(crate) mod browser_import;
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
#[cfg(test)]
#[path = "../config_settings/watch_tests.rs"]
mod config_settings_tests;
#[path = "../context_menu_share/macos.rs"]
pub(crate) mod context_menu_share;
#[cfg(test)]
#[path = "../context_menu_share/tests.rs"]
mod context_menu_share_tests;
#[path = "../control_peer/macos.rs"]
pub(crate) mod control_peer;
#[path = "../control_signals/macos.rs"]
pub(crate) mod control_signals;
#[cfg(test)]
#[path = "../system_contrast/desktop.rs"]
mod desktop_contrast;
#[path = "../import_readers/dia_tabs/macos.rs"]
mod dia_tabs_mac;
#[path = "../import_readers/dia_tabs.rs"]
mod dia_tabs_shared;
#[path = "../library_actions/dialogs/macos.rs"]
pub(crate) mod dialogs;
#[path = "../control_doorbell/unix/platform.rs"]
pub(crate) mod doorbell_admission;
#[path = "../control_doorbell/macos.rs"]
pub(crate) mod doorbell_prompt;
#[path = "../library_actions/unix/macos.rs"]
pub(crate) mod file_rename;
#[path = "../shared_folders/macos.rs"]
pub(crate) mod folder_sharing;
#[path = "../folder_watch/apple.rs"]
pub mod folder_watch;
#[cfg(test)]
#[path = "../instance/unix/forward_tests.rs"]
mod forward_tests;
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
#[cfg(test)]
#[path = "../handoff/pressed.rs"]
mod handoff_pressed;
#[path = "../hidden_pages/macos.rs"]
pub mod hidden_pages_mac;
#[path = "../host_window/macos.rs"]
pub(crate) mod host_window;
#[path = "../hosted_desktop/platform.rs"]
pub(crate) mod hosted_desktop;
#[cfg(test)]
#[path = "../import_run/cases/macos.rs"]
mod import_cases;
#[cfg(test)]
#[path = "../import/tests/macos.rs"]
mod import_tests;
#[cfg(test)]
#[path = "../installed_apps/launch_tests.rs"]
mod installed_app_launch_tests;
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
#[path = "../link_activation/mac/mod.rs"]
pub(crate) mod link_activation;
#[path = "../link_sources/macos.rs"]
pub(crate) mod link_sources;
#[cfg(test)]
#[path = "../native_messaging/linux.rs"]
pub(crate) mod linux_hosts;
#[cfg(test)]
#[path = "../system_probe/linux_login.rs"]
pub(crate) mod linux_login;
#[path = "../little_handoff/macos.rs"]
pub(crate) mod little_handoff;
#[path = "../main_thread/macos.rs"]
pub mod main_thread;
#[path = "../meadow/macos.rs"]
pub mod meadow_mac;
#[path = "../meadow/mod.rs"]
mod meadow_shared;
#[path = "../control_ops/menus/macos.rs"]
pub mod menu_catalog;
#[path = "../content_blocker/menu_pick/macos.rs"]
pub(crate) mod menu_pick;
#[path = "../menu_swatch/macos.rs"]
pub mod menu_swatch;
#[cfg(test)]
#[path = "../menu_tracking/macos_tests.rs"]
mod menu_tracking_tests;
#[path = "../mouse_gestures/mac.rs"]
pub(crate) mod mouse_gestures;
#[path = "../mouse_shortcuts/macos.rs"]
pub(crate) mod mouse_shortcuts;
#[path = "../menu_bridge/macos/mod.rs"]
pub mod native_menu;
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
#[path = "../os_secrets/mod.rs"]
pub mod os_secrets;
#[cfg(test)]
#[path = "../webkit/host/page_save_tests.rs"]
mod page_save_tests;
#[path = "../page_swipe/macos.rs"]
pub(crate) mod page_swipe;
#[path = "../page_window_drag/macos.rs"]
pub(crate) mod page_window_drag;
#[path = "../peek_links/macos.rs"]
pub(crate) mod peek_links;
#[cfg(not(test))]
#[path = "../content_blocker/pick/macos.rs"]
pub(crate) mod pick_observer;
#[cfg(test)]
#[path = "../content_blocker/pick/platform.rs"]
pub(crate) mod pick_observer;
#[path = "../pip_activation/macos.rs"]
pub(crate) mod pip_activation;
#[path = "../plugins/v3/ui/file_dialog/macos.rs"]
pub(crate) mod plugin_dialog;
#[path = "../plugins/os_fs/macos.rs"]
pub(crate) mod plugin_fs;
#[path = "../plugins/v3/host/process/macos.rs"]
pub(crate) mod plugin_process;
#[cfg(test)]
#[path = "../plugins/v3/host/process/macos_tests.rs"]
mod plugin_process_tests;
#[path = "../plugins/secrets/macos.rs"]
pub(crate) mod plugin_secrets;
#[path = "../plugins/v3/host/net/stream/unix/socket.rs"]
pub(crate) mod plugin_socket;
#[path = "../pointer/macos.rs"]
pub(crate) mod pointer_input;
#[path = "../policy/macos.rs"]
pub mod policy;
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
#[path = "../spawn/pty.rs"]
pub mod pty;
#[cfg(test)]
#[path = "../download_mover/quarantine_tests.rs"]
mod quarantine_tests;
#[path = "../recorder/macos.rs"]
pub(crate) mod recorder;
#[path = "../sync_engine/recovery_kit/macos.rs"]
pub(crate) mod recovery_kit;
#[path = "../relaunch/macos.rs"]
pub(crate) mod relaunch;
#[path = "../relaunch/bundle.rs"]
pub(crate) mod relaunch_bundle;
#[cfg(test)]
#[path = "../relaunch/environment.rs"]
mod relaunch_environment;
#[path = "../plugins/v3/safe_mode/macos.rs"]
pub(crate) mod safe_mode;
#[path = "../screen_capture/macos.rs"]
pub(crate) mod screen_capture;
#[path = "../scripting/macos.rs"]
pub mod scripting;
#[path = "../scroll_bars/macos.rs"]
pub(crate) mod scroll_bars;
#[path = "../scroll_phase/macos/mod.rs"]
pub(crate) mod scroll_phase;
#[path = "../scroll_phase/cancel.rs"]
pub(crate) mod scroll_phase_cancel;
#[path = "../scroll_zoom/macos.rs"]
pub(crate) mod scroll_zoom;
#[path = "../scroll_zoom/device_kinds/mod.rs"]
pub(crate) mod scroll_zoom_device_kinds;
#[path = "../sidebar_edge/macos.rs"]
pub(crate) mod sidebar_edge;
#[path = "../ipc/unix/macos.rs"]
pub(crate) mod socket_access;
#[path = "../updater/staged_copies/macos.rs"]
pub(crate) mod staged_copies;
#[path = "../symbols/macos.rs"]
pub(crate) mod symbols;
#[path = "../sync_engine/actions/macos.rs"]
pub mod sync_actions;
#[cfg(test)]
#[path = "../sync_engine/keys/adopting.rs"]
pub(crate) mod sync_key_adoption;
#[path = "../sync_engine/keys/macos.rs"]
pub(crate) mod sync_keys;
#[path = "../synthetic_input/macos/mod.rs"]
pub(crate) mod synthetic_input;
#[path = "../synthetic_input/characters.rs"]
pub(crate) mod synthetic_input_characters;
#[path = "../system_contrast/macos.rs"]
pub(crate) mod system_contrast;
#[path = "../telemetry_events/platform/macos.rs"]
pub(crate) mod system_metrics;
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
#[cfg(test)]
#[path = "../telemetry_snapshot/macos_tests.rs"]
mod telemetry_snapshot_tests;
#[path = "../text_services/macos.rs"]
pub(crate) mod text_services;
#[path = "../dev_hot_tokens/macos.rs"]
pub(crate) mod token_watcher;
#[path = "../undo_reopen/macos.rs"]
pub(crate) mod undo_reopen;
#[path = "../relaunch/no_update.rs"]
mod update_relaunch;
#[path = "../desktop_update_worker/platform.rs"]
pub(crate) mod update_worker;
#[cfg(test)]
#[path = "../premain/uptime.rs"]
pub(crate) mod uptime;
#[path = "../screen_share/webkit_capture.rs"]
mod webkit_capture;
#[path = "../screen_share/webkit_display.rs"]
mod webkit_display;
#[path = "../webkit/host/macos.rs"]
pub(crate) mod webkit_host;
#[cfg(test)]
#[path = "../host_window/corners.rs"]
pub(crate) mod window_corners;
#[path = "../window_frames/macos/mod.rs"]
pub(crate) mod window_frames;
#[path = "../window_present/macos.rs"]
pub(crate) mod window_present;
#[path = "../window_roles/macos.rs"]
pub mod window_roles;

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
    pub use crate::platform::boot::*;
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

pub(crate) use update_relaunch::take_update;
#[cfg(test)]
pub(crate) use update_relaunch::{UpdateFlags, update_flags};

pub mod meadow {
    pub use super::meadow_mac::{self as mac, Shown, shown};
    pub use super::meadow_shared::*;
}

pub mod hidden_pages {
    pub use super::hidden_pages_mac as mac;
}

pub mod dia_tabs {
    pub use super::dia_tabs_mac::{SystemDia, read_from_dia};
    pub use super::dia_tabs_shared::*;
}

pub mod dev_hot_tokens {
    pub use super::token_watcher::Watcher;
    pub use crate::dev_hot_tokens_shared::*;
}

pub mod shell {
    pub use crate::native_ui::shell_shared::*;
}

pub mod spawn {
    pub use super::pty;
    pub use crate::spawn_shared::*;
}

#[path = "../app_icon_choice"]
pub mod app_icon_choice {
    #[path = "macos.rs"]
    mod platform;

    include!("../app_icon_choice/mod.rs");
}

#[path = "../power_up"]
pub mod power_up {
    #[path = "macos.rs"]
    mod platform;

    include!("../power_up/mod.rs");
}

#[path = "../coordinator/platform/macos.rs"]
pub(crate) mod coordinator_platform;

#[path = "../shell"]
pub mod app_shell {
    #[path = "macos.rs"]
    mod platform;

    include!("../shell/mod.rs");
}

#[path = "../file_arms"]
pub mod file_arms {
    #[cfg(test)]
    mod tests;

    include!("../file_arms/mod.rs");
}

#[cfg(test)]
#[path = "../import_readers/adversarial_tests"]
mod adversarial_tests {
    mod macos;

    include!("../import_readers/adversarial_tests.rs");
}

#[cfg(unix)]
#[path = "../native_messaging"]
pub mod messaging {
    pub(crate) mod stamp {
        pub(crate) mod warm;

        include!("../native_messaging/stamp.rs");
    }
    #[cfg(test)]
    mod tests {
        mod macos;

        include!("../native_messaging/tests.rs");
    }

    include!("../native_messaging/mod.rs");
}

#[path = "../updater"]
pub mod updater {
    #[path = "macos.rs"]
    pub(crate) mod platform;

    include!("../updater/mod.rs");
}

#[path = "../sync_engine/folder_watch/active.rs"]
pub(crate) mod sync_folder_watch;

#[cfg(test)]
#[path = "../shared_folders/bindings/round_tests/macos.rs"]
mod shared_folder_tests;
