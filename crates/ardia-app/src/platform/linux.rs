#[path = "../secrets/linux.rs"]
pub(crate) mod account_secrets;
#[path = "../child_cpu/counters.rs"]
pub(crate) mod child_counters;
#[path = "../child_cpu/linux.rs"]
pub(crate) mod child_cpu;
#[path = "../import_readers/chromium_secrets/linux.rs"]
pub(crate) mod chromium_secrets;
#[path = "../system_contrast/linux.rs"]
pub(crate) mod contrast_portal;
#[path = "../control_peer/linux.rs"]
pub(crate) mod control_peer;
#[path = "../system_contrast/desktop.rs"]
pub(crate) mod desktop_contrast;
#[path = "../library_actions/unix/linux.rs"]
pub(crate) mod file_rename;
#[path = "../hosted_desktop/linux.rs"]
pub(crate) mod hosted_desktop;
#[path = "../ipc/platform/linux.rs"]
pub(crate) mod ipc_launch;
#[path = "../system_probe/linux_login.rs"]
pub(crate) mod linux_login;
#[path = "../notifications/linux.rs"]
pub(crate) mod notifications;
#[path = "../plugins/secrets/linux.rs"]
pub(crate) mod plugin_secrets;
#[path = "../popup_host/platform.rs"]
mod popup_host;
#[path = "../premain/linux.rs"]
pub(crate) mod premain;
#[path = "../plugins/v3/inspector/proc_stats/linux.rs"]
pub(crate) mod proc_stats;
#[path = "../plugins/v3/host/process/linux.rs"]
pub(crate) mod process_parent;
#[path = "../plugins/programs/os/layout.rs"]
pub(crate) mod program_layout;
#[path = "../plugins/v3/safe_mode/platform.rs"]
pub(crate) mod safe_mode;
#[path = "../system_setup/linux.rs"]
pub(crate) mod setup_driver;
#[path = "../sync_engine/keys/linux.rs"]
pub(crate) mod sync_keys;
#[path = "../system_probe/linux.rs"]
pub(crate) mod system_probe;
#[path = "../system_state/linux.rs"]
pub(crate) mod system_state;

#[path = "../linux_update_kind.rs"]
pub mod linux_update_kind;
#[path = "../linux_updates.rs"]
pub mod linux_updates;

pub(crate) mod launch {
    pub use super::{linux_update_kind, linux_updates};
    pub use crate::boot::platform::*;
}

pub(crate) const DESKTOP_OS: Option<ardia_platform::OsKind> = Some(ardia_platform::OsKind::Linux);

pub(crate) use contrast_portal::follow as observe_contrast;
