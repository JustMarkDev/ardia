pub use ardia_sync::keys::*;
use std::path::{Path, PathBuf};

#[cfg(any(target_os = "linux", windows, test))]
mod adopting;
#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod backend;

pub use backend::*;

#[cfg(all(test, not(windows)))]
mod windows;
#[cfg(all(test, not(windows)))]
pub use windows::SealedKeyStore;

pub fn uses_keychain(data_dir: &Path, scratch: bool) -> bool {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|home| !home.is_empty())
        .map(PathBuf::from);
    let default = crate::cli::default_data_dir(home.as_deref(), &|name| std::env::var(name).ok());
    !scratch && data_dir == default
}

#[cfg(test)]
mod tests;
