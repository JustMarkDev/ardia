#[cfg(not(target_os = "macos"))]
mod backoff;
#[cfg(not(any(target_os = "macos", windows)))]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(target_os = "macos"))]
mod notify_backend;
mod paths;
#[cfg(any(test, not(target_os = "macos")))]
mod streams;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
pub use macos::FolderWatcher;
#[cfg(not(target_os = "macos"))]
pub use notify_backend::FolderWatcher;
pub use paths::{resolved, touches};

pub type OnChange = Box<dyn Fn(Vec<String>) + Send + Sync>;

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::write_until_seen;
