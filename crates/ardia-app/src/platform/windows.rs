#[path = "../secrets/windows.rs"]
pub(crate) mod account_secrets;
#[path = "../child_cpu/counters.rs"]
pub(crate) mod child_counters;
#[path = "../child_cpu/windows.rs"]
pub(crate) mod child_cpu;
#[path = "../control_peer/backend.rs"]
pub(crate) mod control_peer;
#[cfg(test)]
#[path = "../system_contrast/desktop.rs"]
mod desktop_contrast;
#[path = "../hosted_desktop/platform.rs"]
pub(crate) mod hosted_desktop;
#[path = "../ipc/platform/launch.rs"]
pub(crate) mod ipc_launch;
#[cfg(test)]
#[path = "../system_probe/linux_login.rs"]
pub(crate) mod linux_login;
#[path = "../notifications/windows.rs"]
pub(crate) mod notifications;
#[path = "../plugins/secrets/windows.rs"]
pub(crate) mod plugin_secrets;
#[path = "../popup_host/windows.rs"]
mod popup_host;
#[path = "../premain/windows.rs"]
pub(crate) mod premain;
#[path = "../plugins/v3/inspector/proc_stats/windows.rs"]
pub(crate) mod proc_stats;
#[path = "../plugins/programs/os/windows.rs"]
pub(crate) mod program_layout;
#[path = "../plugins/v3/safe_mode/windows.rs"]
pub(crate) mod safe_mode;
#[path = "../system_setup/windows.rs"]
pub(crate) mod setup_driver;
#[path = "../sync_engine/keys/windows.rs"]
pub(crate) mod sync_keys;
#[path = "../system_probe/windows.rs"]
pub(crate) mod system_probe;
#[path = "../system_state/windows.rs"]
pub(crate) mod system_state;

pub(crate) use crate::boot::platform as launch;

pub(crate) const DESKTOP_OS: Option<ardia_platform::OsKind> = Some(ardia_platform::OsKind::Windows);

pub(crate) fn observe_contrast(_: std::sync::Weak<crate::coordinator::AppCoordinator>) {}
