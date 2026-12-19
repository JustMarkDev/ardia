#[cfg_attr(target_os = "linux", path = "../host/platform/linux.rs")]
#[cfg_attr(windows, path = "../host/platform/windows.rs")]
pub(crate) mod host;
#[cfg_attr(windows, path = "../owner_check/windows.rs")]
#[cfg_attr(not(windows), path = "../owner_check/platform.rs")]
pub(crate) mod owner_check;
#[path = "../store/durable/sync.rs"]
pub(crate) mod sync;
#[path = "../drive/oauth/token_store.rs"]
mod token_store;
#[cfg_attr(windows, path = "../vault_cloud/windows.rs")]
#[cfg_attr(not(windows), path = "../vault_cloud/platform.rs")]
pub(crate) mod vault_cloud;
