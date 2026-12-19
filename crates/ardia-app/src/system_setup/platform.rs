#[path = "background.rs"]
pub mod background;
#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod driver;

pub use driver::{PlatformSystem, desktop};
