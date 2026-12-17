#[cfg(any(test, windows))]
mod hydration;

#[cfg(target_os = "macos")]
#[path = "vault_cloud/macos.rs"]
mod platform;
#[cfg(windows)]
#[path = "vault_cloud/windows.rs"]
mod platform;
#[cfg(not(any(target_os = "macos", windows)))]
#[path = "vault_cloud/plain.rs"]
mod platform;

pub use platform::ubiquity;
