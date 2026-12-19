#[cfg(any(test, windows))]
mod hydration;

#[cfg_attr(target_os = "macos", path = "vault_cloud/macos.rs")]
#[cfg_attr(windows, path = "vault_cloud/windows.rs")]
mod platform;

pub use platform::ubiquity;
