#[cfg_attr(target_os = "macos", path = "macos.rs")]
mod backend;
mod paths;
#[cfg(any(test, not(target_os = "macos")))]
mod streams;

pub use backend::FolderWatcher;
pub use paths::{resolved, touches};

pub type OnChange = Box<dyn Fn(Vec<String>) + Send + Sync>;

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::write_until_seen;
