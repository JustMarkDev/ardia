#[path = "../secrets/backend.rs"]
pub(crate) mod account_secrets;
#[cfg(test)]
#[path = "../child_cpu/counters.rs"]
pub(crate) mod child_counters;
#[path = "../child_cpu/platform.rs"]
pub(crate) mod child_cpu;
#[path = "../import_readers/chromium_secrets/platform.rs"]
pub(crate) mod chromium_secrets;
#[path = "../cli/platform.rs"]
pub(crate) mod cli;
#[path = "../control_peer/backend.rs"]
pub(crate) mod control_peer;
#[cfg(test)]
#[path = "../system_contrast/desktop.rs"]
mod desktop_contrast;
#[cfg(unix)]
#[path = "../control_doorbell/unix/platform.rs"]
pub(crate) mod doorbell_admission;
#[path = "../hosted_desktop/platform.rs"]
pub(crate) mod hosted_desktop;
#[path = "../ipc/platform/launch.rs"]
pub(crate) mod ipc_launch;
#[cfg(all(test, unix))]
#[path = "../native_messaging/linux.rs"]
pub(crate) mod linux_hosts;
#[cfg(test)]
#[path = "../system_probe/linux_login.rs"]
pub(crate) mod linux_login;
#[cfg(unix)]
#[path = "../native_messaging/platform.rs"]
pub(crate) mod native_messaging;
#[path = "../notifications/platform.rs"]
pub(crate) mod notifications;
#[path = "../os_secrets/mod.rs"]
pub mod os_secrets;
#[cfg_attr(unix, path = "../plugins/os_fs/platform.rs")]
#[cfg_attr(not(unix), path = "../plugins/os_fs/unsupported.rs")]
pub(crate) mod plugin_fs;
#[path = "../plugins/secrets/keychain.rs"]
pub(crate) mod plugin_secrets;
#[cfg(unix)]
#[path = "../plugins/v3/host/net/stream/unix/socket.rs"]
pub(crate) mod plugin_socket;
#[path = "../popup_host/platform.rs"]
mod popup_host;
#[path = "../premain/platform.rs"]
pub(crate) mod premain;
#[path = "../plugins/v3/inspector/proc_stats/platform.rs"]
pub(crate) mod proc_stats;
#[cfg(unix)]
#[path = "../plugins/v3/host/process/parent.rs"]
pub(crate) mod process_parent;
#[path = "../plugins/programs/os/layout.rs"]
pub(crate) mod program_layout;
#[cfg(test)]
#[path = "../relaunch/environment.rs"]
mod relaunch_environment;
#[path = "../plugins/v3/safe_mode/platform.rs"]
pub(crate) mod safe_mode;
#[path = "../shell/platform/native.rs"]
pub(crate) mod shell_backend;
#[cfg(test)]
#[path = "../sync_engine/keys/adopting.rs"]
pub(crate) mod sync_key_adoption;
#[path = "../sync_engine/keys/backend.rs"]
pub(crate) mod sync_keys;
#[path = "../sync_engine/actions/platform/reauth.rs"]
pub(crate) mod sync_reauth;
#[path = "../system_probe/platform.rs"]
pub(crate) mod system_probe;
#[path = "../system_state/platform.rs"]
pub(crate) mod system_state;
#[path = "../relaunch/no_update.rs"]
mod update_relaunch;
#[path = "../desktop_update_worker/platform.rs"]
pub(crate) mod update_worker;
#[cfg(test)]
#[path = "../premain/uptime.rs"]
pub(crate) mod uptime;

pub(crate) use crate::platform::boot as launch;

pub(crate) const DESKTOP_OS: Option<ardia_platform::OsKind> = None;

pub(crate) fn observe_contrast(_: std::sync::Weak<crate::coordinator::AppCoordinator>) {}

#[cfg(unix)]
pub(crate) fn discard_staged(dir: std::os::fd::BorrowedFd<'_>, staged: &str) {
    let _ = ardia_fs::atomic::unlink_at(dir, staged);
}

#[cfg(unix)]
pub(crate) fn publish_staged(
    _dir: std::os::fd::RawFd,
    _staged: &std::ffi::CStr,
    _name: &str,
) -> crate::plugins::os_fs::Published {
    crate::plugins::os_fs::Published::Failed
}

pub(crate) use update_relaunch::take_update;
#[cfg(test)]
pub(crate) use update_relaunch::{UpdateFlags, update_flags};

#[path = "../updater"]
pub mod updater {
    #[path = "platform.rs"]
    pub(crate) mod platform;

    include!("../updater/mod.rs");
}
