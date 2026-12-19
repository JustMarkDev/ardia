#[path = "../secrets/backend.rs"]
pub(crate) mod account_secrets;
#[cfg(test)]
#[path = "../child_cpu/counters.rs"]
pub(crate) mod child_counters;
#[path = "../child_cpu/platform.rs"]
pub(crate) mod child_cpu;
#[path = "../import_readers/chromium_secrets/platform.rs"]
pub(crate) mod chromium_secrets;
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
#[path = "../notifications/platform.rs"]
pub(crate) mod notifications;
#[path = "../plugins/secrets/keychain.rs"]
pub(crate) mod plugin_secrets;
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
#[path = "../plugins/v3/safe_mode/platform.rs"]
pub(crate) mod safe_mode;
#[path = "../sync_engine/keys/backend.rs"]
pub(crate) mod sync_keys;
#[path = "../system_probe/platform.rs"]
pub(crate) mod system_probe;
#[path = "../system_state/platform.rs"]
pub(crate) mod system_state;

pub(crate) use crate::boot::platform as launch;

pub(crate) const DESKTOP_OS: Option<ardia_platform::OsKind> = None;

pub(crate) fn observe_contrast(_: std::sync::Weak<crate::coordinator::AppCoordinator>) {}
