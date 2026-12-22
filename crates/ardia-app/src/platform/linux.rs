#[path = "../secrets/linux.rs"]
pub(crate) mod account_secrets;
#[path = "../child_cpu/counters.rs"]
pub(crate) mod child_counters;
#[path = "../child_cpu/linux.rs"]
pub(crate) mod child_cpu;
#[path = "../import_readers/chromium_secrets/linux.rs"]
pub(crate) mod chromium_secrets;
#[path = "../cli/platform.rs"]
pub(crate) mod cli;
#[path = "../system_contrast/linux.rs"]
pub(crate) mod contrast_portal;
#[path = "../control_peer/linux.rs"]
pub(crate) mod control_peer;
#[path = "../system_contrast/desktop.rs"]
pub(crate) mod desktop_contrast;
#[path = "../control_doorbell/unix/linux.rs"]
pub(crate) mod doorbell_admission;
#[cfg(test)]
#[path = "../control_doorbell/tests/linux.rs"]
mod doorbell_tests;
#[path = "../library_actions/unix/linux.rs"]
pub(crate) mod file_rename;
#[path = "../global_hotkey/linux.rs"]
pub(crate) mod global_hotkey;
#[cfg(test)]
#[path = "../host_window/linux_tests.rs"]
mod host_window_tests;
#[path = "../hosted_desktop/linux.rs"]
pub(crate) mod hosted_desktop;
#[path = "../ipc/platform/linux.rs"]
pub(crate) mod ipc_launch;
#[cfg(test)]
#[path = "../plugins/legacy_install/legacy_install_tests.rs"]
mod legacy_install_tests;
#[path = "../native_messaging/linux.rs"]
pub(crate) mod linux_hosts;
#[path = "../system_probe/linux_login.rs"]
pub(crate) mod linux_login;
#[path = "../menu_bridge/linux.rs"]
pub mod native_menu;
#[path = "../native_messaging/linux/platform.rs"]
pub(crate) mod native_messaging;
#[cfg(test)]
#[path = "../webkit/host/notification_tests.rs"]
mod notification_tests;
#[path = "../notifications/linux.rs"]
pub(crate) mod notifications;
#[path = "../os_secrets/linux.rs"]
pub mod os_secrets;
#[path = "../plugins/os_fs/linux.rs"]
mod plugin_exchange;
#[path = "../plugins/os_fs/platform.rs"]
pub(crate) mod plugin_fs;
#[cfg(test)]
#[path = "../plugins/v3/host/process/linux_tests.rs"]
mod plugin_process_tests;
#[path = "../plugins/secrets/linux.rs"]
pub(crate) mod plugin_secrets;
#[path = "../plugins/v3/host/net/stream/unix/linux.rs"]
pub(crate) mod plugin_socket;
#[path = "../popup_host/platform.rs"]
mod popup_host;
#[path = "../premain/linux.rs"]
pub(crate) mod premain;
#[cfg(test)]
#[path = "private_bus.rs"]
pub(crate) mod private_bus;
#[path = "../plugins/v3/inspector/proc_stats/linux.rs"]
pub(crate) mod proc_stats;
#[cfg(test)]
#[path = "../plugins/v3/inspector/proc_stats/live_tests.rs"]
mod proc_stats_tests;
#[path = "../plugins/v3/host/process/linux.rs"]
pub(crate) mod process_parent;
#[cfg(test)]
#[path = "../plugins/programs/program_launcher_tests.rs"]
mod program_launcher_tests;
#[path = "../plugins/programs/os/layout.rs"]
pub(crate) mod program_layout;
#[path = "../relaunch/linux.rs"]
pub(crate) mod relaunch;
#[path = "../relaunch/environment.rs"]
mod relaunch_environment;
#[path = "../plugins/v3/safe_mode/platform.rs"]
pub(crate) mod safe_mode;
#[path = "../screen_capture/linux.rs"]
pub(crate) mod screen_capture;
#[path = "../system_setup/linux.rs"]
pub(crate) mod setup_driver;
#[path = "../shell/linux.rs"]
pub(crate) mod shell_backend;
#[cfg(test)]
#[path = "../spawn/linux_tests.rs"]
mod spawn_tests;
#[path = "../sync_engine/keys/adopting.rs"]
pub(crate) mod sync_key_adoption;
#[path = "../sync_engine/keys/linux.rs"]
pub(crate) mod sync_keys;
#[path = "../sync_engine/actions/platform/linux_reauth.rs"]
pub(crate) mod sync_reauth;
#[path = "../system_probe/linux.rs"]
pub(crate) mod system_probe;
#[path = "../system_state/linux.rs"]
pub(crate) mod system_state;
#[path = "../desktop_update_worker/linux.rs"]
pub(crate) mod update_worker;
#[path = "../premain/uptime.rs"]
pub(crate) mod uptime;

#[path = "../linux_update_kind.rs"]
pub mod linux_update_kind;
#[path = "../linux_updates.rs"]
pub mod linux_updates;

pub(crate) mod launch {
    pub use super::{linux_update_kind, linux_updates};
    pub use crate::platform::boot::*;
}

pub(crate) const DESKTOP_OS: Option<ardia_platform::OsKind> = Some(ardia_platform::OsKind::Linux);

pub(crate) use contrast_portal::follow as observe_contrast;
pub(crate) use plugin_exchange::{discard_staged, publish_staged};

pub(crate) use crate::linux_update_kind::take_relaunch as take_update;

pub(crate) use crate::relaunch::RelaunchFlags as UpdateFlags;

pub(crate) fn update_flags(config: &crate::coordinator::CoordinatorConfig) -> UpdateFlags {
    config.relaunch_flags.clone()
}

#[path = "../updater"]
pub mod updater {
    #[path = "desktop/active.rs"]
    pub(crate) mod platform;

    include!("../updater/mod.rs");
}
