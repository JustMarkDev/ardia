#[path = "../secrets/windows.rs"]
pub(crate) mod account_secrets;
#[path = "../child_cpu/counters.rs"]
pub(crate) mod child_counters;
#[path = "../child_cpu/windows.rs"]
pub(crate) mod child_cpu;
#[path = "../cli/windows.rs"]
pub(crate) mod cli;
#[path = "../control_peer/backend.rs"]
pub(crate) mod control_peer;
#[cfg(test)]
#[path = "../system_contrast/desktop.rs"]
mod desktop_contrast;
#[path = "../global_hotkey/windows.rs"]
pub(crate) mod global_hotkey;
#[path = "../hosted_desktop/platform.rs"]
pub(crate) mod hosted_desktop;
#[path = "../ipc/platform/launch.rs"]
pub(crate) mod ipc_launch;
#[cfg(test)]
#[path = "../plugins/os_fs/lease_tests.rs"]
mod lease_tests;
#[cfg(test)]
#[path = "../system_probe/linux_login.rs"]
pub(crate) mod linux_login;
#[path = "../menu_bridge/windows.rs"]
pub mod native_menu;
#[cfg(test)]
#[path = "../webkit/host/notification_tests.rs"]
mod notification_tests;
#[path = "../notifications/windows.rs"]
pub(crate) mod notifications;
#[path = "../os_secrets/mod.rs"]
pub mod os_secrets;
#[path = "../plugins/os_fs/windows.rs"]
pub(crate) mod plugin_fs;
#[path = "../plugins/secrets/windows.rs"]
pub(crate) mod plugin_secrets;
#[path = "../popup_host/windows.rs"]
mod popup_host;
#[path = "../premain/windows.rs"]
pub(crate) mod premain;
#[path = "../plugins/v3/inspector/proc_stats/windows.rs"]
pub(crate) mod proc_stats;
#[cfg(test)]
#[path = "../plugins/v3/inspector/proc_stats/live_tests.rs"]
mod proc_stats_tests;
#[path = "../plugins/programs/os/windows.rs"]
pub(crate) mod program_layout;
#[path = "../relaunch/environment.rs"]
mod relaunch_environment;
#[path = "../plugins/v3/safe_mode/windows.rs"]
pub(crate) mod safe_mode;
#[path = "../screen_capture/windows.rs"]
pub(crate) mod screen_capture;
#[path = "../system_setup/windows.rs"]
pub(crate) mod setup_driver;
#[path = "../shell/platform/native.rs"]
pub(crate) mod shell_backend;
#[path = "../sync_engine/keys/adopting.rs"]
pub(crate) mod sync_key_adoption;
#[path = "../sync_engine/keys/windows.rs"]
pub(crate) mod sync_keys;
#[path = "../sync_engine/actions/platform/reauth.rs"]
pub(crate) mod sync_reauth;
#[path = "../system_probe/windows.rs"]
pub(crate) mod system_probe;
#[path = "../system_state/windows.rs"]
pub(crate) mod system_state;
#[path = "../relaunch/no_update.rs"]
mod update_relaunch;
#[path = "../desktop_update_worker/platform.rs"]
pub(crate) mod update_worker;
#[cfg(test)]
#[path = "../premain/uptime.rs"]
pub(crate) mod uptime;

pub(crate) use crate::platform::boot as launch;

pub(crate) const DESKTOP_OS: Option<ardia_platform::OsKind> = Some(ardia_platform::OsKind::Windows);

pub(crate) fn observe_contrast(_: std::sync::Weak<crate::coordinator::AppCoordinator>) {}

pub(crate) use update_relaunch::take_update;
pub(crate) use update_relaunch::{UpdateFlags, update_flags};

#[path = "../updater"]
pub mod updater {
    #[path = "desktop/active.rs"]
    pub(crate) mod platform;

    include!("../updater/mod.rs");
}
