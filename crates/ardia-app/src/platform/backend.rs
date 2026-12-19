#[path = "../secrets/backend.rs"]
pub(crate) mod account_secrets;
#[cfg(test)]
#[path = "../child_cpu/counters.rs"]
pub(crate) mod child_counters;
#[path = "../child_cpu/platform.rs"]
pub(crate) mod child_cpu;
#[path = "../import_readers/chromium_secrets/platform.rs"]
pub(crate) mod chromium_secrets;
#[path = "../hosted_desktop/platform.rs"]
pub(crate) mod hosted_desktop;
#[path = "../plugins/secrets/keychain.rs"]
pub(crate) mod plugin_secrets;
#[path = "../premain/platform.rs"]
pub(crate) mod premain;
#[path = "../plugins/v3/inspector/proc_stats/platform.rs"]
pub(crate) mod proc_stats;
#[cfg(unix)]
#[path = "../plugins/v3/host/process/parent.rs"]
pub(crate) mod process_parent;
#[path = "../plugins/programs/os/layout.rs"]
pub(crate) mod program_layout;
