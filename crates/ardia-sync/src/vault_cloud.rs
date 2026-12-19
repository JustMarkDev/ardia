#[cfg(any(test, windows))]
mod hydration;

#[cfg_attr(target_os = "macos", path = "vault_cloud/macos.rs")]
#[cfg_attr(windows, path = "vault_cloud/windows.rs")]
mod platform;

pub use platform::*;

#[cfg(unix)]
fn temporary_folder() -> Option<std::path::PathBuf> {
    let staging = std::env::temp_dir().join(format!(".ardia-sync-new-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&staging).ok()?;
    Some(staging)
}
