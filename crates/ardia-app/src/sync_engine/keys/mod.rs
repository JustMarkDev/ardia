pub use ardia_sync::keys::*;
use std::path::{Path, PathBuf};

#[cfg(any(target_os = "linux", windows, test))]
mod adopting;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(windows, test))]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::{SecretServiceKeyStore, store_for};
#[cfg(target_os = "macos")]
pub use macos::{KeychainKeyStore, store_for};
#[cfg(any(windows, test))]
pub use windows::SealedKeyStore;
#[cfg(windows)]
pub use windows::store_for;

pub fn uses_keychain(data_dir: &Path, scratch: bool) -> bool {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|home| !home.is_empty())
        .map(PathBuf::from);
    let default = crate::cli::default_data_dir(home.as_deref(), &|name| std::env::var(name).ok());
    !scratch && data_dir == default
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub fn store_for(data_dir: &Path, _scratch: bool) -> Box<dyn KeyStore> {
    Box::new(FileKeyStore::new(data_dir))
}

#[cfg(test)]
mod tests;
