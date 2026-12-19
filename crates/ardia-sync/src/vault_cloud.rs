#[cfg(any(test, windows))]
pub(crate) mod hydration;

pub use crate::platform::vault_cloud::*;

#[cfg(unix)]
pub(crate) fn temporary_folder() -> Option<std::path::PathBuf> {
    let staging = std::env::temp_dir().join(format!(".ardia-sync-new-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&staging).ok()?;
    Some(staging)
}
