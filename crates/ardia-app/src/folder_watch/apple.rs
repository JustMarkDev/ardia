#[path = "macos.rs"]
mod backend;
mod paths;
#[cfg(test)]
mod streams;

pub use backend::FolderWatcher;
pub use paths::{OnChange, resolved, touches};

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::write_until_seen;
#[cfg(test)]
#[path = "tests/macos.rs"]
mod test_backend;
